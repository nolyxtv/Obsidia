//! Règles pures, sans aucun appel Windows.
use obsidia_core::{Commande, Etat, Niveau, Piste};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Écart sous lequel deux volumes sont considérés égaux (arrondis du pilote).
/// Inférieur à 1 %, le plus petit pas du mélangeur Windows.
const TOLERANCE: f32 = 0.004;
/// Délai pendant lequel une commande prime sur une relecture différente.
const GRACE_COMMANDE: Duration = Duration::from_millis(250);
/// Délai pendant lequel une piste sans session reste affichée (flux fermé puis rouvert).
pub const GRACE_ABSENCE: Duration = Duration::from_secs(2);

/// Volume utilisable, ou None pour NaN.
pub fn borner(v: f32) -> Option<f32> { (!v.is_nan()).then(|| v.clamp(0.0, 1.0)) }

/// Crête bornée et arrondie au 1/256 : un écart invisible ne provoque pas de rendu.
pub fn borner_crete(v: f32) -> f32 { (borner(v).unwrap_or(0.0) * 256.0).round() / 256.0 }

pub fn proches(a: f32, b: f32) -> bool { (a - b).abs() <= TOLERANCE }

/// Réglage partiel : seuls les champs présents sont à appliquer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reglage { pub volume: Option<f32>, pub muet: Option<bool> }

impl Reglage {
    fn recouvrir(&self, n: &mut Niveau) {
        if let Some(v) = self.volume { n.volume = v }
        if let Some(m) = self.muet { n.muet = m }
    }
}

/// Commandes en attente. Une rafale sur le même curseur se réduit à sa dernière valeur.
#[derive(Debug, Default, PartialEq)]
pub struct Commandes { pub general: Reglage, pub pistes: HashMap<String, Reglage> }

impl Commandes {
    pub fn est_vide(&self) -> bool { self.general == Reglage::default() && self.pistes.is_empty() }

    /// Range la commande si elle vise quelque chose d'affiché dans `etat`, et l'y reflète aussitôt.
    /// Renvoie None si elle est ignorée, sinon Some(l'état visible a changé).
    pub fn accepter(&mut self, c: Commande, etat: &mut Etat) -> Option<bool> {
        let (cle, r) = match c {
            Commande::Volume { cle, volume } => (Some(cle), Reglage { volume: Some(borner(volume)?), muet: None }),
            Commande::Muet { cle, muet } => (Some(cle), Reglage { volume: None, muet: Some(muet) }),
            Commande::VolumeGeneral(v) => (None, Reglage { volume: Some(borner(v)?), muet: None }),
            Commande::MuetGeneral(m) => (None, Reglage { volume: None, muet: Some(m) }),
        };
        let niveau = match &cle {
            Some(cle) => &mut etat.pistes.iter_mut().find(|p| p.cle == *cle)?.niveau,
            None => &mut etat.general.as_mut()?.niveau,
        };
        let avant = *niveau;
        r.recouvrir(niveau);
        let attente = match cle {
            Some(cle) => self.pistes.entry(cle).or_default(),
            None => &mut self.general,
        };
        attente.volume = r.volume.or(attente.volume);
        attente.muet = r.muet.or(attente.muet);
        Some(avant != *niveau)
    }

    /// Superpose les commandes pas encore appliquées à un état fraîchement relu.
    pub fn recouvrir(&self, etat: &mut Etat) {
        if let Some(g) = &mut etat.general { self.general.recouvrir(&mut g.niveau) }
        for p in &mut etat.pistes {
            if let Some(r) = self.pistes.get(&p.cle) { r.recouvrir(&mut p.niveau) }
        }
    }
}

/// Dernière valeur demandée depuis Obsidia pour une piste, tant que rien d'extérieur ne la contredit.
/// Elle évite que le curseur saute en arrière et sert à aligner, une seule fois, une session
/// rouverte par l'application. Un changement extérieur l'annule : Obsidia ne se bat jamais.
#[derive(Debug, Default)]
pub struct Consigne { volume: Option<(f32, Instant)>, muet: Option<(bool, Instant)> }

impl Consigne {
    pub fn demander(&mut self, r: Reglage, maintenant: Instant) {
        let fin = maintenant + GRACE_COMMANDE;
        if let Some(v) = r.volume { self.volume = Some((v, fin)) }
        if let Some(m) = r.muet { self.muet = Some((m, fin)) }
    }

    /// Ce qu'il faut imposer à une session qui vient d'apparaître.
    pub fn reglage(&self) -> Reglage {
        Reglage { volume: self.volume.map(|c| c.0), muet: self.muet.map(|c| c.0) }
    }

    /// Valeur à afficher selon la relecture, et échéance de réexamen si un écart est encore toléré.
    pub fn resoudre(&mut self, lu: Niveau, maintenant: Instant) -> (Niveau, Option<Instant>) {
        let (mut affiche, mut echeance) = (lu, None);
        if let Some((v, fin)) = self.volume {
            if proches(v, lu.volume) { affiche.volume = v }
            else if maintenant < fin { affiche.volume = v; echeance = Some(fin) }
            else { self.volume = None }
        }
        if let Some((m, fin)) = self.muet {
            if m == lu.muet {}
            else if maintenant < fin { affiche.muet = m; echeance = Some(echeance.map_or(fin, |e: Instant| e.min(fin))) }
            else { self.muet = None }
        }
        (affiche, echeance)
    }
}

/// Une session audio telle que relue.
#[derive(Clone, Debug)]
pub struct SessionLue {
    pub cle: String,
    pub nom: String,
    pub exe: Option<PathBuf>,
    pub niveau: Niveau,
    pub crete: f32,
    pub active: bool,
}

/// Regroupe les sessions par clé, triées par nom (sans casse) puis clé.
///
/// Sessions divergentes : la piste affiche le volume le plus fort, et n'est muette que si toutes
/// ses sessions le sont. La règle ignore volontairement l'activité : le curseur ne bouge pas quand
/// une session se met à jouer ou s'arrête.
pub fn regrouper(sessions: impl IntoIterator<Item = SessionLue>) -> Vec<Piste> {
    let mut groupes: BTreeMap<String, Piste> = BTreeMap::new();
    for s in sessions {
        match groupes.get_mut(&s.cle) {
            None => {
                groupes.insert(s.cle.clone(), Piste { cle: s.cle, nom: s.nom, exe: s.exe, niveau: s.niveau, crete: s.crete, active: s.active });
            }
            Some(p) => {
                p.niveau.volume = p.niveau.volume.max(s.niveau.volume);
                p.niveau.muet &= s.niveau.muet;
                p.crete = p.crete.max(s.crete);
                p.active |= s.active;
                // Deux exécutables homonymes : choix indépendant de l'ordre d'énumération.
                if s.exe.is_some() && (p.exe.is_none() || s.exe < p.exe) { p.exe = s.exe; p.nom = s.nom }
            }
        }
    }
    let mut pistes: Vec<Piste> = groupes.into_values().collect();
    trier(&mut pistes);
    pistes
}

fn trier(pistes: &mut [Piste]) { pistes.sort_by_cached_key(|p| (p.nom.to_lowercase(), p.cle.clone())) }

/// Garde brièvement les pistes dont toutes les sessions viennent de disparaître, pour qu'une
/// application qui ferme et rouvre son flux ne clignote pas.
#[derive(Default)]
pub struct Presence(HashMap<String, (Piste, Option<Instant>)>);

impl Presence {
    /// Ajoute aux pistes présentes celles absentes depuis peu ; renvoie la prochaine disparition.
    pub fn completer(&mut self, pistes: &mut Vec<Piste>, maintenant: Instant) -> Option<Instant> {
        let mut echeance: Option<Instant> = None;
        let presentes: HashMap<&str, &Piste> = pistes.iter().map(|p| (p.cle.as_str(), p)).collect();
        let mut gardees = Vec::new();
        self.0.retain(|cle, (piste, fin)| {
            if presentes.contains_key(cle.as_str()) { return true }
            let fin = *fin.get_or_insert(maintenant + GRACE_ABSENCE);
            if maintenant >= fin { return false }
            piste.crete = 0.0;
            piste.active = false;
            gardees.push(piste.clone());
            echeance = Some(echeance.map_or(fin, |e| e.min(fin)));
            true
        });
        for p in pistes.iter() {
            self.0.insert(p.cle.clone(), (p.clone(), None));
        }
        if !gardees.is_empty() {
            pistes.append(&mut gardees);
            trier(pistes);
        }
        echeance
    }

    pub fn regler(&mut self, cle: &str, r: Reglage) {
        if let Some((p, _)) = self.0.get_mut(cle) { r.recouvrir(&mut p.niveau) }
    }
}

/// Descriptions laissées par l'outil de compilation, qui ne disent rien de l'application.
const DESCRIPTIONS_VAGUES: [&str; 6] =
    ["bootstrappackagedgame", "electron", "application", "launcher", "todo: <file description>", "java(tm) platform se binary"];

/// Nom affiché : la description de l'exécutable si elle est parlante, sinon le fichier sans « .exe ».
pub fn nom_lisible(description: Option<&str>, fichier: &str) -> String {
    let d = description.unwrap_or("").trim();
    let bas = d.to_lowercase();
    let parlante = d.chars().any(char::is_alphanumeric)
        && !d.chars().any(char::is_control)
        && d.chars().count() <= 60
        && !bas.ends_with(".exe")
        && !DESCRIPTIONS_VAGUES.contains(&bas.as_str());
    if parlante { d.to_owned() } else { sans_exe(fichier).to_owned() }
}

fn sans_exe(fichier: &str) -> &str {
    match fichier.len().checked_sub(4) {
        Some(n) if n > 0 && fichier.is_char_boundary(n) && fichier[n..].eq_ignore_ascii_case(".exe") => &fichier[..n],
        _ => fichier,
    }
}

/// Nom de l'exécutable contenu dans un identifiant de session Windows
/// (« {sortie}|\Device\HarddiskVolume3\...\app.exe%b{guid} »).
pub fn fichier_depuis_identifiant(id: &str) -> Option<&str> {
    let chemin = id.split_once('|')?.1.split("%b").next()?;
    let (_, fichier) = chemin.rsplit_once('\\')?;
    (!fichier.is_empty()).then_some(fichier)
}

/// Convertit les pixels BGRA d'une icône en RGBA. Sans canal alpha (anciennes icônes), l'opacité
/// vient du masque, dont les pixels non nuls sont transparents.
pub fn bgra_vers_rgba(pixels: &mut [u8], masque: Option<&[u8]>) {
    let sans_alpha = pixels.chunks_exact(4).all(|p| p[3] == 0);
    for (i, p) in pixels.chunks_exact_mut(4).enumerate() {
        p.swap(0, 2);
        if sans_alpha {
            let transparent = masque.is_some_and(|m| m.get(i * 4).is_some_and(|&v| v != 0));
            p[3] = if transparent { 0 } else { 255 };
        }
    }
}

/// Convertit des pixels BGRA prémultipliés (images du shell) en RGBA non prémultiplié.
pub fn premultiplie_vers_rgba(pixels: &mut [u8]) {
    for p in pixels.chunks_exact_mut(4) {
        p.swap(0, 2);
        let a = p[3] as u32;
        for c in &mut p[..3] { *c = (*c as u32 * 255 + a / 2).checked_div(a).unwrap_or(0).min(255) as u8 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use obsidia_core::General;

    fn niv(volume: f32, muet: bool) -> Niveau { Niveau { volume, muet } }
    fn ses(cle: &str, nom: &str, n: Niveau, crete: f32, active: bool) -> SessionLue {
        SessionLue { cle: cle.into(), nom: nom.into(), exe: Some(format!("C:\\{cle}").into()), niveau: n, crete, active }
    }
    fn etat() -> Etat {
        Etat {
            general: Some(General { peripherique: "Casque".into(), niveau: niv(0.5, false), crete: 0.0 }),
            pistes: regrouper([ses("a.exe", "A", niv(0.5, false), 0.0, false), ses("b.exe", "B", niv(0.8, false), 0.0, false)]),
            erreur: None,
        }
    }
    fn vol(cle: &str, volume: f32) -> Commande { Commande::Volume { cle: cle.into(), volume } }

    #[test]
    fn bornes() {
        assert_eq!(borner(f32::NAN), None);
        assert_eq!(borner(f32::INFINITY), Some(1.0));
        assert_eq!(borner(f32::NEG_INFINITY), Some(0.0));
        assert_eq!(borner(-0.2), Some(0.0));
        assert_eq!(borner(0.42), Some(0.42));
        assert_eq!(borner_crete(f32::NAN), 0.0);
        assert_eq!(borner_crete(3.0), 1.0);
        assert_eq!(borner_crete(0.0001), 0.0);
    }

    #[test]
    fn regroupement_divergent() {
        let a = ses("x.exe", "X", niv(0.2, true), 0.1, false);
        let b = ses("x.exe", "X", niv(0.7, false), 0.6, true);
        for ordre in [[a.clone(), b.clone()], [b, a]] {
            let p = regrouper(ordre);
            assert_eq!(p.len(), 1);
            assert_eq!(p[0].niveau, niv(0.7, false));
            assert_eq!(p[0].crete, 0.6);
            assert!(p[0].active);
        }
        let tous = regrouper([ses("x.exe", "X", niv(0.2, true), 0., false), ses("x.exe", "X", niv(0.3, true), 0., false)]);
        assert!(tous[0].niveau.muet);
    }

    #[test]
    fn homonymes_independants_de_l_ordre() {
        let mut a = ses("x.exe", "Un", niv(1., false), 0., false);
        a.exe = Some("C:\\1\\x.exe".into());
        let mut b = ses("x.exe", "Deux", niv(1., false), 0., false);
        b.exe = Some("C:\\2\\x.exe".into());
        let mut c = ses("x.exe", "x", niv(1., false), 0., false);
        c.exe = None;
        assert_eq!(regrouper([a.clone(), b.clone(), c.clone()]), regrouper([c, b, a]));
    }

    #[test]
    fn ordre_stable() {
        let noms = |v: Vec<Piste>| v.into_iter().map(|p| p.cle).collect::<Vec<_>>();
        let s = |cle: &str, nom: &str, active| ses(cle, nom, niv(1., false), if active { 0.9 } else { 0. }, active);
        let attendu = ["d.exe", "a.exe", "b.exe", "z.exe"];
        assert_eq!(noms(regrouper([s("z.exe", "spotify", true), s("b.exe", "Jeu", true), s("a.exe", "jeu", false), s("d.exe", "Discord", false)])), attendu);
        assert_eq!(noms(regrouper([s("d.exe", "Discord", true), s("a.exe", "jeu", true), s("b.exe", "Jeu", false), s("z.exe", "spotify", false)])), attendu);
    }

    #[test]
    fn rafale_fusionnee_et_visible_aussitot() {
        let (mut c, mut e) = (Commandes::default(), etat());
        for i in 0..=100 { c.accepter(vol("a.exe", i as f32 / 100.0), &mut e); }
        assert_eq!(c.accepter(Commande::Muet { cle: "a.exe".into(), muet: true }, &mut e), Some(true));
        assert_eq!(c.accepter(Commande::VolumeGeneral(7.0), &mut e), Some(true));
        assert_eq!(c.accepter(Commande::MuetGeneral(false), &mut e), Some(false));
        assert_eq!(c.pistes.len(), 1);
        assert_eq!(c.pistes["a.exe"], Reglage { volume: Some(1.0), muet: Some(true) });
        assert_eq!(c.general, Reglage { volume: Some(1.0), muet: Some(false) });
        assert_eq!(e.pistes[0].niveau, niv(1.0, true));
        assert_eq!(e.general.as_ref().unwrap().niveau, niv(1.0, false));
        // Une relecture plus ancienne que les commandes ne fait pas reculer le curseur.
        let mut relu = etat();
        c.recouvrir(&mut relu);
        assert_eq!(relu, e);
    }

    #[test]
    fn commandes_ignorees() {
        let (mut c, mut e) = (Commandes::default(), etat());
        assert_eq!(c.accepter(vol("inconnue.exe", 0.1), &mut e), None);
        assert_eq!(c.accepter(vol("a.exe", f32::NAN), &mut e), None);
        assert_eq!(c.accepter(Commande::VolumeGeneral(f32::NAN), &mut e), None);
        e.general = None;
        assert_eq!(c.accepter(Commande::VolumeGeneral(0.2), &mut e), None);
        assert!(c.est_vide());
        assert_eq!(e.pistes, etat().pistes);
    }

    #[test]
    fn consigne_sans_saut_puis_changement_externe() {
        let t = Instant::now();
        let mut c = Consigne::default();
        c.demander(Reglage { volume: Some(0.3), muet: Some(true) }, t);
        // Relecture en retard : la demande reste affichée, avec un réexamen prévu.
        assert_eq!(c.resoudre(niv(0.9, false), t), (niv(0.3, true), Some(t + GRACE_COMMANDE)));
        // Arrondi du pilote : valeur demandée conservée, même longtemps après.
        let tard = t + Duration::from_secs(60);
        assert_eq!(c.resoudre(niv(0.302, true), tard), (niv(0.3, true), None));
        assert_eq!(c.reglage(), Reglage { volume: Some(0.3), muet: Some(true) });
        // Changement extérieur : il gagne et la consigne est oubliée.
        assert_eq!(c.resoudre(niv(0.6, true), tard), (niv(0.6, true), None));
        assert_eq!(c.reglage(), Reglage { volume: None, muet: Some(true) });
        assert_eq!(c.resoudre(niv(0.3, false), tard), (niv(0.3, false), None));
        assert_eq!(c.reglage(), Reglage::default());
    }

    #[test]
    fn piste_rouverte_ne_clignote_pas() {
        let t = Instant::now();
        let mut pr = Presence::default();
        let pleine = regrouper([ses("a.exe", "A", niv(0.5, false), 0.4, true), ses("b.exe", "B", niv(1., false), 0., false)]);
        let mut p = pleine.clone();
        assert_eq!(pr.completer(&mut p, t), None);
        // A disparaît : gardée à sa place, silencieuse, et réglable.
        let mut p = vec![pleine[1].clone()];
        let fin = pr.completer(&mut p, t).unwrap();
        assert_eq!((p[0].cle.as_str(), p[0].crete, p[0].active), ("a.exe", 0.0, false));
        pr.regler("a.exe", Reglage { volume: Some(0.1), muet: None });
        let mut p = vec![pleine[1].clone()];
        assert_eq!(pr.completer(&mut p, t + GRACE_ABSENCE / 2), Some(fin));
        assert_eq!(p[0].niveau.volume, 0.1);
        // Elle revient, puis repart : un nouveau délai commence.
        let mut p = pleine.clone();
        assert_eq!(pr.completer(&mut p, fin), None);
        assert_eq!(p, pleine);
        let mut p = vec![pleine[1].clone()];
        assert_eq!(pr.completer(&mut p, fin), Some(fin + GRACE_ABSENCE));
        let mut p = vec![pleine[1].clone()];
        assert_eq!(pr.completer(&mut p, fin + GRACE_ABSENCE), None);
        assert_eq!(p.len(), 1);
    }

    #[test]
    fn noms() {
        assert_eq!(nom_lisible(Some("  Google Chrome "), "chrome.exe"), "Google Chrome");
        assert_eq!(nom_lisible(Some("Electron"), "Truc.EXE"), "Truc");
        assert_eq!(nom_lisible(Some("jeu.exe"), "jeu.exe"), "jeu");
        assert_eq!(nom_lisible(Some(" "), "é"), "é");
        assert_eq!(nom_lisible(None, ".exe"), ".exe");
        assert_eq!(fichier_depuis_identifiant(r"{0.0.0}.{ab}|\Device\HarddiskVolume3\Jeux\Mon Jeu.exe%b{00}"), Some("Mon Jeu.exe"));
        assert_eq!(fichier_depuis_identifiant("{0.0.0}.{ab}|#%b{00}"), None);
        assert_eq!(fichier_depuis_identifiant(""), None);
    }

    #[test]
    fn pixels() {
        let mut p = vec![10, 20, 30, 128, 1, 2, 3, 0];
        bgra_vers_rgba(&mut p, None);
        assert_eq!(p, [30, 20, 10, 128, 3, 2, 1, 0]);
        let mut p = vec![10, 20, 30, 0, 1, 2, 3, 0];
        bgra_vers_rgba(&mut p, Some(&[0, 0, 0, 0, 255, 255, 255, 0]));
        assert_eq!(p, [30, 20, 10, 255, 3, 2, 1, 0]);
        let mut p = vec![0, 64, 128, 128, 9, 8, 7, 255, 5, 5, 5, 0];
        premultiplie_vers_rgba(&mut p);
        assert_eq!(p, [255, 128, 0, 128, 7, 8, 9, 255, 0, 0, 0, 0]);
    }
}
