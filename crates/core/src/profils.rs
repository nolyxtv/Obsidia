//! Profils : des niveaux enregistrés par application, et leur stockage.
//!
//! Règles de suivi (voir [`Profils::suivre`]) :
//! - un état avec `erreur`, ou sans volume général (l'état initial du moteur, avant sa
//!   première lecture), n'apprend rien : il est ignoré ;
//! - une application n'est considérée comme partie qu'après [`DELAI_ABSENCE`] d'absence,
//!   constatée par des états sans erreur. Une liste vide ou incomplète pendant un instant
//!   (changement de sortie audio, par exemple) n'écrase donc aucun réglage manuel ;
//! - au démarrage avec un profil actif sauvegardé, les applications déjà présentes ne sont
//!   pas touchées : seules celles qui apparaissent ensuite sont réglées.
use crate::{Commande, Etat, Niveau, Piste};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
    time::{Duration, Instant, SystemTime},
};

/// Longueur maximale d'un nom, en caractères.
const NOM_MAX: usize = 40;
/// Écart de volume en dessous duquel deux niveaux sont considérés comme égaux.
const TOLERANCE: f32 = 0.005;
/// Durée d'absence à partir de laquelle une application est considérée comme partie.
const DELAI_ABSENCE: Duration = Duration::from_secs(2);

/// Le volume général n'est jamais enregistré dans un profil.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Profil { pub nom: String, pub niveaux: BTreeMap<String, Niveau> }

/// L'égalité ne porte que sur ce qui est enregistré (liste et profil actif), pas sur le suivi.
#[derive(Clone, Debug, Default)]
pub struct Profils {
    liste: Vec<Profil>,
    actif: Option<usize>,
    /// Applications déjà prises en compte ; `Some(t)` = absente depuis `t`.
    vues: BTreeMap<String, Option<Instant>>,
    /// false tant que les applications présentes au démarrage ne sont pas connues.
    amorce: bool,
    /// Avant l'amorce : début de la période sans aucune application.
    vide_depuis: Option<Instant>,
}

impl PartialEq for Profils {
    fn eq(&self, autre: &Self) -> bool {
        self.liste == autre.liste && self.actif == autre.actif
    }
}

impl Profils {
    pub fn liste(&self) -> &[Profil] { &self.liste }
    pub fn actif(&self) -> Option<usize> { self.actif }

    /// Crée un profil à partir des pistes présentes et l'active.
    pub fn creer(&mut self, nom: &str, etat: &Etat) -> Result<usize, String> {
        let nom = self.valider_nom(nom, None)?;
        verifier_lisible(etat)?;
        self.liste.push(Profil { nom, niveaux: niveaux(etat).collect() });
        let i = self.liste.len() - 1;
        self.actif = Some(i);
        self.marquer_presentes(etat);
        Ok(i)
    }

    /// Remplace les niveaux des pistes présentes, garde ceux des absentes.
    pub fn mettre_a_jour(&mut self, i: usize, etat: &Etat) -> Result<(), String> {
        let profil = self.liste.get_mut(i).ok_or_else(introuvable)?;
        verifier_lisible(etat)?;
        profil.niveaux.extend(niveaux(etat));
        Ok(())
    }

    pub fn renommer(&mut self, i: usize, nom: &str) -> Result<(), String> {
        if i >= self.liste.len() { return Err(introuvable()); }
        self.liste[i].nom = self.valider_nom(nom, Some(i))?;
        Ok(())
    }

    /// Supprimer le profil actif désactive les profils, sans changer aucun volume.
    pub fn supprimer(&mut self, i: usize) {
        if i >= self.liste.len() { return; }
        self.liste.remove(i);
        self.actif = match self.actif {
            Some(a) if a == i => None,
            Some(a) if a > i => Some(a - 1),
            a => a,
        };
    }

    /// Active un profil et rend les commandes à envoyer. Les pistes hors profil ne bougent pas.
    /// Un indice invalide ne change rien.
    pub fn activer(&mut self, i: usize, etat: &Etat) -> Vec<Commande> {
        let Some(profil) = self.liste.get(i) else { return vec![] };
        let commandes = etat.pistes.iter().flat_map(|p| commandes_pour(profil, p)).collect();
        self.actif = Some(i);
        self.marquer_presentes(etat);
        commandes
    }

    pub fn desactiver(&mut self) { self.actif = None; }

    /// À appeler à chaque nouvel état : règle UNE fois chaque application qui vient
    /// d'apparaître selon le profil actif, sans jamais écraser un réglage manuel ensuite.
    ///
    /// Une application absente moins de [`DELAI_ABSENCE`] n'est pas réglée à son retour, et
    /// les états avec erreur ou sans volume général sont ignorés. Le premier état utile après
    /// un chargement ne fait que noter les applications présentes.
    pub fn suivre(&mut self, etat: &Etat) -> Vec<Commande> { self.suivre_a(etat, Instant::now()) }

    fn suivre_a(&mut self, etat: &Etat, maintenant: Instant) -> Vec<Commande> {
        let ecoule = |t: Instant| maintenant.saturating_duration_since(t) >= DELAI_ABSENCE;
        self.vues.retain(|_, absente| !absente.is_some_and(ecoule));
        if !self.amorce && self.vide_depuis.is_some_and(ecoule) { self.amorce = true; }

        if etat.erreur.is_some() || etat.general.is_none() {
            // On ne sait plus qui est là : les absences non confirmées repartent de zéro.
            self.vues.values_mut().for_each(|absente| *absente = None);
            self.vide_depuis = None;
            return vec![];
        }
        if !self.amorce {
            if etat.pistes.is_empty() {
                self.vide_depuis.get_or_insert(maintenant);
            } else {
                self.marquer_presentes(etat);
            }
            return vec![];
        }

        for (cle, absente) in &mut self.vues {
            if !etat.pistes.iter().any(|p| p.cle == *cle) { absente.get_or_insert(maintenant); }
        }
        let profil = self.actif.and_then(|i| self.liste.get(i));
        let mut commandes = vec![];
        for piste in &etat.pistes {
            if let Some(absente) = self.vues.get_mut(&piste.cle) {
                *absente = None;
                continue;
            }
            self.vues.insert(piste.cle.clone(), None);
            if let Some(profil) = profil { commandes.extend(commandes_pour(profil, piste)); }
        }
        commandes
    }

    /// true si une piste présente diffère du profil actif.
    pub fn modifie(&self, etat: &Etat) -> bool {
        self.actif.and_then(|i| self.liste.get(i))
            .is_some_and(|profil| etat.pistes.iter().any(|p| !commandes_pour(profil, p).is_empty()))
    }

    /// Les pistes présentes, et elles seules, sont considérées comme déjà réglées.
    fn marquer_presentes(&mut self, etat: &Etat) {
        self.vues = etat.pistes.iter().map(|p| (p.cle.clone(), None)).collect();
        self.amorce = true;
        self.vide_depuis = None;
    }

    /// Nom nettoyé, ou message d'erreur. `sauf` : profil en cours de renommage.
    fn valider_nom(&self, nom: &str, sauf: Option<usize>) -> Result<String, String> {
        let nom = nettoyer_nom(nom);
        if nom.is_empty() { return Err("Donnez un nom au profil.".into()); }
        if nom.chars().count() > NOM_MAX {
            return Err(format!("Ce nom est trop long ({NOM_MAX} caractères maximum)."));
        }
        let pris = self.liste.iter().enumerate()
            .any(|(j, p)| Some(j) != sauf && replier(&p.nom) == replier(&nom));
        if pris { return Err(format!("Un profil s'appelle déjà « {nom} ».")); }
        Ok(nom)
    }
}

fn introuvable() -> String { "Ce profil n'existe plus.".into() }

/// Refuse d'enregistrer un profil quand l'audio n'a pas pu être lu.
fn verifier_lisible(etat: &Etat) -> Result<(), String> {
    if etat.erreur.is_some() && etat.pistes.is_empty() {
        return Err("Impossible de lire les volumes pour le moment. Réessayez dans un instant.".into());
    }
    Ok(())
}

fn niveaux(etat: &Etat) -> impl Iterator<Item = (String, Niveau)> + '_ {
    etat.pistes.iter().filter(|p| p.niveau.volume.is_finite()).map(|p| {
        (p.cle.clone(), Niveau { volume: p.niveau.volume.clamp(0.0, 1.0), muet: p.niveau.muet })
    })
}

/// Ce qu'il faut envoyer pour amener une piste au niveau du profil (rien si elle y est déjà).
/// La sourdine est coupée après le réglage du volume et mise avant : jamais d'à-coup sonore.
fn commandes_pour(profil: &Profil, piste: &Piste) -> Vec<Commande> {
    let Some(cible) = profil.niveaux.get(&piste.cle) else { return vec![] };
    let mut commandes = vec![];
    let ecart = (cible.volume - piste.niveau.volume).abs();
    if ecart.is_nan() || ecart > TOLERANCE {
        commandes.push(Commande::Volume { cle: piste.cle.clone(), volume: cible.volume });
    }
    if cible.muet != piste.niveau.muet {
        let muet = Commande::Muet { cle: piste.cle.clone(), muet: cible.muet };
        commandes.insert(if cible.muet { 0 } else { commandes.len() }, muet);
    }
    commandes
}

fn nettoyer_nom(nom: &str) -> String {
    nom.replace(char::is_control, " ").trim().to_owned()
}

/// Forme servant à comparer les noms sans tenir compte de la casse, accents compris.
fn replier(nom: &str) -> String { nom.to_uppercase().to_lowercase() }

// --- Stockage ---------------------------------------------------------------------------

const VERSION: u64 = 1;
const FICHIER: &str = "profils.json";

enum Lieu { Aucun, Introuvable, Dossier(PathBuf) }

/// Fichier `data/profils.json` à côté de l'exe.
pub struct Stockage {
    lieu: Lieu,
    /// Le dernier chargement n'a pas pu lire un fichier existant : il faut en garder une copie.
    non_lu: AtomicBool,
}

#[derive(serde::Serialize)]
struct Contenu<'a> { version: u64, actif: Option<usize>, profils: &'a [Profil] }

enum Lecture { Absent, Bon(Value), Futur, Corrompu, Illisible(io::Error) }

impl Stockage {
    pub fn a_cote_de_l_exe() -> Self {
        let dossier = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("data")));
        Self::nouveau(dossier.map_or(Lieu::Introuvable, Lieu::Dossier))
    }
    /// `dossier` contient directement `profils.json` ; il est créé au premier enregistrement.
    pub fn dans(dossier: PathBuf) -> Self { Self::nouveau(Lieu::Dossier(dossier)) }
    /// Ne lit ni n'écrit rien.
    pub fn aucun() -> Self { Self::nouveau(Lieu::Aucun) }

    fn nouveau(lieu: Lieu) -> Self { Self { lieu, non_lu: AtomicBool::new(false) } }

    /// Ne panique jamais ; le second élément est un avertissement éventuel en français.
    pub fn charger(&self) -> (Profils, Option<String>) {
        let vide = |message: String| (Profils::default(), Some(message));
        let dossier = match &self.lieu {
            Lieu::Aucun => return (Profils::default(), None),
            Lieu::Introuvable => return vide(sans_dossier()),
            Lieu::Dossier(d) => d,
        };
        let lecture = lire(&dossier.join(FICHIER));
        self.non_lu.store(matches!(lecture, Lecture::Illisible(_)), Ordering::Relaxed);
        match lecture {
            Lecture::Absent => (Profils::default(), None),
            Lecture::Bon(valeur) => {
                let (profils, nettoye) = interpreter(&valeur);
                (profils, nettoye.then(|| format!(
                    "Certains réglages des profils n'étaient pas valides et ont été corrigés. Avant \
                     le prochain enregistrement, le fichier d'origine sera copié sous le nom « {} ».",
                    nom_de_copie(dossier)
                )))
            }
            Lecture::Futur => vide(version_future()),
            Lecture::Corrompu => vide(match mettre_de_cote(dossier) {
                Ok(copie) => format!(
                    "Le fichier des profils était abîmé. Il a été mis de côté sous le nom « {copie} »."
                ),
                Err(e) => format!(
                    "Le fichier des profils est abîmé et n'a pas pu être mis de côté ({}).", raison(&e)
                ),
            }),
            Lecture::Illisible(e) => vide(format!("Impossible de lire les profils ({}).", raison(&e))),
        }
    }

    /// Écrit un fichier temporaire puis remplace l'ancien. N'écrase jamais un fichier abîmé,
    /// non lu, ou écrit par une version plus récente. Un fichier dont le contenu a été corrigé
    /// au chargement est d'abord copié.
    pub fn enregistrer(&self, p: &Profils) -> Result<(), String> {
        let dossier = match &self.lieu {
            Lieu::Aucun => return Ok(()),
            Lieu::Introuvable => return Err(sans_dossier()),
            Lieu::Dossier(d) => d,
        };
        let echec = |e: io::Error| {
            format!("Impossible d'enregistrer les profils dans « {} » ({}).", dossier.display(), raison(&e))
        };
        fs::create_dir_all(dossier).map_err(echec)?;
        let copier = match lire(&dossier.join(FICHIER)) {
            Lecture::Absent => false,
            Lecture::Bon(valeur) => self.non_lu.load(Ordering::Relaxed) || interpreter(&valeur).1,
            Lecture::Corrompu => true,
            Lecture::Futur => return Err(version_future()),
            Lecture::Illisible(e) => return Err(echec(e)),
        };
        let contenu = Contenu { version: VERSION, actif: p.actif, profils: &p.liste };
        let octets = serde_json::to_vec_pretty(&contenu).map_err(|e| echec(e.into()))?;
        // L'original reste en place jusqu'au remplacement : un échec ne fait rien perdre.
        let copie = if copier { Some(garder_copie(dossier).map_err(echec)?) } else { None };
        if let Err(e) = ecrire(dossier, &octets) {
            // L'original est intact : inutile d'accumuler une copie à chaque nouvel essai.
            if let Some(copie) = copie { let _ = fs::remove_file(copie); }
            return Err(echec(e));
        }
        self.non_lu.store(false, Ordering::Relaxed);
        supprimer_orphelins(dossier);
        Ok(())
    }
}

fn sans_dossier() -> String { "Le dossier d'Obsidia est introuvable : les profils ne sont pas enregistrés.".into() }

fn version_future() -> String {
    "Les profils viennent d'une version plus récente d'Obsidia. Ils sont laissés intacts : \
     mettez Obsidia à jour pour les utiliser.".into()
}

fn raison(e: &io::Error) -> String {
    match e.kind() {
        ErrorKind::PermissionDenied => "accès refusé".into(),
        ErrorKind::StorageFull => "disque plein".into(),
        ErrorKind::NotFound => "dossier introuvable".into(),
        ErrorKind::AlreadyExists | ErrorKind::NotADirectory => "un fichier porte le nom du dossier".into(),
        _ => e.raw_os_error().map_or("erreur inconnue".into(), |c| format!("erreur Windows {c}")),
    }
}

/// Réessaie brièvement : un antivirus peut bloquer un fichier quelques instants.
fn insister<T>(mut action: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for _ in 0..4 {
        match action() {
            // 32 et 33 : fichier utilisé ou verrouillé par un autre programme.
            Err(e) if e.kind() == ErrorKind::PermissionDenied
                || matches!(e.raw_os_error(), Some(32 | 33)) => std::thread::sleep(Duration::from_millis(25)),
            resultat => return resultat,
        }
    }
    action()
}

fn lire(chemin: &Path) -> Lecture {
    let octets = match insister(|| fs::read(chemin)) {
        Ok(o) => o,
        Err(e) if e.kind() == ErrorKind::NotFound => return Lecture::Absent,
        Err(e) => return Lecture::Illisible(e),
    };
    // Le Bloc-notes peut ajouter une marque UTF-8 en tête de fichier.
    let json = octets.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&octets);
    let Ok(valeur) = serde_json::from_slice::<Value>(json) else { return Lecture::Corrompu };
    match valeur.get("version").and_then(Value::as_u64) {
        Some(v) if v > VERSION => Lecture::Futur,
        Some(VERSION) if valeur.get("profils").is_some_and(Value::is_array) => Lecture::Bon(valeur),
        _ => Lecture::Corrompu,
    }
}

/// Premier nom libre pour conserver l'ancien fichier.
fn nom_de_copie(dossier: &Path) -> String {
    let mut n = 1u64;
    loop {
        let nom = format!("profils.abime-{n}.json");
        if fs::symlink_metadata(dossier.join(&nom)).is_err() { return nom; }
        n += 1;
    }
}

/// Renomme le fichier vers un nom libre et rend ce nom.
fn mettre_de_cote(dossier: &Path) -> io::Result<String> {
    let nom = nom_de_copie(dossier);
    insister(|| fs::rename(dossier.join(FICHIER), dossier.join(&nom)))?;
    Ok(nom)
}

/// Copie le fichier sous un nom libre, sans jamais écraser une copie existante.
fn garder_copie(dossier: &Path) -> io::Result<PathBuf> {
    let octets = insister(|| fs::read(dossier.join(FICHIER)))?;
    let copie = dossier.join(nom_de_copie(dossier));
    let mut fichier = fs::File::create_new(&copie)?;
    if let Err(e) = fichier.write_all(&octets).and_then(|()| fichier.sync_all()) {
        drop(fichier);
        let _ = fs::remove_file(&copie);
        return Err(e);
    }
    Ok(copie)
}

/// Âge à partir duquel un fichier temporaire n'est plus considéré comme en cours d'écriture.
const AGE_ORPHELIN: Duration = Duration::from_secs(3600);

/// true pour `profils.json.<pid>-<numéro>.tmp`, exactement comme [`ecrire`] les nomme.
fn est_temporaire(nom: &str) -> bool {
    let nombre = |s: &str| s.parse::<u32>().is_ok_and(|n| n.to_string() == s);
    nom.strip_prefix(FICHIER)
        .and_then(|n| n.strip_prefix('.')?.strip_suffix(".tmp")?.split_once('-'))
        .is_some_and(|(pid, numero)| nombre(pid) && nombre(numero))
}

/// Supprime les fichiers temporaires laissés par un arrêt brutal. Un échec est sans gravité.
fn supprimer_orphelins(dossier: &Path) {
    for entree in fs::read_dir(dossier).into_iter().flatten().flatten() {
        if !entree.file_name().to_str().is_some_and(est_temporaire) { continue; }
        // Relu sur le fichier lui-même : la date donnée par le dossier peut être en retard.
        let ancien = fs::symlink_metadata(entree.path()).is_ok_and(|m| {
            m.is_file() && m.modified().is_ok_and(|d| {
                SystemTime::now().duration_since(d).is_ok_and(|age| age >= AGE_ORPHELIN)
            })
        });
        if ancien { let _ = fs::remove_file(entree.path()); }
    }
}

fn ecrire(dossier: &Path, octets: &[u8]) -> io::Result<()> {
    static NUMERO: AtomicU32 = AtomicU32::new(0);
    let numero = NUMERO.fetch_add(1, Ordering::Relaxed);
    let temporaire = dossier.join(format!("{FICHIER}.{}-{numero}.tmp", std::process::id()));
    let resultat = fs::File::create(&temporaire)
        .and_then(|mut f| { f.write_all(octets)?; f.sync_all() })
        // Sous Windows, fs::rename remplace la destination en une seule opération.
        .and_then(|()| insister(|| fs::rename(&temporaire, dossier.join(FICHIER))));
    if resultat.is_err() { let _ = fs::remove_file(&temporaire); }
    resultat
}

/// Lit le contenu en gardant tout ce qui est récupérable ; true si quelque chose a été corrigé.
fn interpreter(valeur: &Value) -> (Profils, bool) {
    let mut profils = Profils::default();
    let mut corrige = false;
    let actif = valeur.get("actif").filter(|a| !a.is_null());
    let entrees = valeur.get("profils").and_then(Value::as_array);
    for (i, entree) in entrees.into_iter().flatten().enumerate() {
        let Some(lus) = entree.get("niveaux").and_then(Value::as_object) else {
            corrige = true;
            continue;
        };
        let mut niveaux = BTreeMap::new();
        for (cle, n) in lus {
            // Un volume NaN est écrit `null` en JSON : l'application est alors oubliée.
            let volume = n.get("volume").and_then(Value::as_f64);
            let (Some(volume), false) = (volume, cle.trim().is_empty()) else {
                corrige = true;
                continue;
            };
            let muet = n.get("muet").and_then(Value::as_bool);
            corrige |= muet.is_none() || !(0.0..=1.0).contains(&volume);
            let niveau = Niveau { volume: volume.clamp(0.0, 1.0) as f32, muet: muet.unwrap_or(false) };
            niveaux.insert(cle.clone(), niveau);
        }
        let lu = entree.get("nom").and_then(Value::as_str).unwrap_or("");
        let nom = nom_libre(&profils, lu);
        corrige |= nom != lu;
        if actif.and_then(Value::as_u64) == Some(i as u64) { profils.actif = Some(profils.liste.len()); }
        profils.liste.push(Profil { nom, niveaux });
    }
    corrige |= actif.is_some() && profils.actif.is_none();
    (profils, corrige)
}

/// Nom valide le plus proche de `lu` : raccourci, ou suivi de « (2) » s'il est déjà pris.
fn nom_libre(profils: &Profils, lu: &str) -> String {
    let propre = nettoyer_nom(lu);
    let base = if propre.is_empty() { "Profil sans nom" } else { &propre };
    let couper = |max: usize| base.chars().take(max).collect::<String>().trim_end().to_owned();
    let mut nom = couper(NOM_MAX);
    let mut n = 2;
    while profils.valider_nom(&nom, None).is_err() {
        let suffixe = format!(" ({n})");
        nom = couper(NOM_MAX - suffixe.len()) + &suffixe;
        n += 1;
    }
    nom
}

#[cfg(test)]
#[path = "tests_profils.rs"]
mod tests;
