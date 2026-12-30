//! Boucle du thread dédié : dort jusqu'à une commande, une notification ou une échéance.
use crate::com::*;
use crate::icones::{self, Demande};
use crate::logique::*;
use crate::partage::{Boite, Partage, Vivant};
use crate::processus::Noms;
use obsidia_core::{Etat, General};
use std::collections::{HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::Result;
use windows::Win32::Foundation::ERROR_NOT_FOUND;

/// Le réveil de Windows est arrondi à ~15,6 ms : 30 ms donnent environ 30 lectures par seconde.
const CRETES: Duration = Duration::from_millis(30);
/// Des flux sont ouverts mais silencieux : on guette seulement le retour du son.
const CRETES_SILENCE: Duration = Duration::from_millis(100);
/// Silence nécessaire avant de ralentir.
const FIN_DU_SON: Duration = Duration::from_secs(1);
/// Filet de sécurité : tout est normalement signalé par Windows.
const RELECTURE: Duration = Duration::from_secs(10);
/// Seconde lecture après une notification, qui peut précéder le changement réel.
const RELECTURE_APRES_SIGNAL: Duration = Duration::from_millis(500);
const REPRISE: Duration = Duration::from_secs(2);

const AUCUNE_SORTIE: &str = "Aucune sortie audio détectée. Branchez un casque ou des enceintes.";
const SERVICE_MUET: &str = "Le service audio de Windows ne répond pas. Nouvelle tentative en cours.";

pub fn lancer(partage: &Arc<Partage>) {
    let (p, vivant) = (partage.clone(), Vivant::new(partage));
    let lance = std::thread::Builder::new().name("obsidia-audio".into()).spawn(move || {
        let _vivant = vivant;
        let icones = icones::lancer(&p);
        while !p.arrete() {
            let fini = catch_unwind(AssertUnwindSafe(|| {
                let _mta = Mta::entrer()?;
                Moteur::new(p.clone(), icones.clone()).tourner();
                Result::Ok(())
            }));
            if p.arrete() { break }
            // COM indisponible ou panique imprévue : on le dit, puis on repart de zéro.
            debug_assert!(!matches!(fini, Ok(Ok(()))));
            p.publier(Etat { erreur: Some(SERVICE_MUET.into()), ..Default::default() }, false);
            let fin = Instant::now() + REPRISE;
            while !p.arrete() && Instant::now() < fin { p.attendre(fin); }
        }
    });
    if lance.is_err() {
        partage.publier(Etat { erreur: Some("Impossible de démarrer le moteur audio.".into()), ..Default::default() }, false);
    }
}

struct Moteur {
    partage: Arc<Partage>,
    icones: Sender<Demande>,
    icones_demandees: HashSet<String>,
    noms: Noms,
    // Détruits dans cet ordre, avant que COM soit quitté.
    sorties: Vec<Sortie>,
    general: Option<VolumeGeneral>,
    enumerateur: Option<Enumerateur>,
    consignes: HashMap<String, Consigne>,
    consigne_generale: Consigne,
    presence: Presence,
    erreur: Option<&'static str>,
    relecture: Instant,
    /// Rien n'est rouvert avant cet instant.
    pause: Instant,
    cretes: Instant,
    dernier_son: Option<Instant>,
}

impl Moteur {
    fn new(partage: Arc<Partage>, icones: Sender<Demande>) -> Self {
        let maintenant = Instant::now();
        Self {
            partage, icones, icones_demandees: HashSet::new(), noms: Noms::default(), sorties: Vec::new(), general: None,
            enumerateur: None, consignes: HashMap::new(), consigne_generale: Consigne::default(), presence: Presence::default(),
            erreur: None, relecture: maintenant, pause: maintenant, cretes: maintenant, dernier_son: None,
        }
    }

    fn tourner(&mut self) {
        let mut echeance = Instant::now();
        loop {
            let b = self.partage.attendre(echeance);
            if self.partage.arrete() { return }
            echeance = self.tour(b);
        }
    }

    /// Traite ce qui attend et renvoie le moment du prochain travail sans signal.
    fn tour(&mut self, b: Boite) -> Instant {
        // Les commandes d'abord : elles visent la sortie que l'utilisateur voyait.
        let mut douteux = !self.executer(&b.commandes);
        if b.niveaux { douteux |= !self.relire_modifies() }

        let maintenant = Instant::now();
        let signale = b.topologie || b.sessions || b.rouvrir || douteux;
        // Retient les derniers niveaux avant de retirer les sessions terminées.
        if b.niveaux && signale { self.publier(maintenant, false); }
        if b.rouvrir {
            // Le service audio s'arrête : ce qu'on rouvrirait aussitôt mourrait avec lui.
            self.fermer();
            self.pause = maintenant + REPRISE;
            self.relecture = self.pause;
        }
        if maintenant >= self.pause && (signale || maintenant >= self.relecture) {
            let suite = if signale { RELECTURE_APRES_SIGNAL } else { RELECTURE };
            self.relecture = maintenant + match self.synchroniser(b.topologie) {
                Ok(complet) => if complet { suite } else { REPRISE },
                Err(_) => { self.fermer(); REPRISE }
            };
        }
        self.lire_cretes(maintenant);
        self.publier(maintenant, b.reveil_du)
    }

    fn sessions(&mut self) -> impl Iterator<Item = &mut Session> { self.sorties.iter_mut().flat_map(|s| &mut s.sessions) }

    /// Faux si un appel a échoué : l'objet visé n'est sans doute plus valable.
    fn executer(&mut self, c: &Commandes) -> bool {
        if c.est_vide() { return true }
        let maintenant = Instant::now();
        let mut ok = true;
        if c.general != Reglage::default() {
            self.consigne_generale.demander(c.general, maintenant);
            if let Some(g) = &mut self.general { ok &= g.regler(c.general).is_ok() }
        }
        for (cle, r) in &c.pistes {
            self.consignes.entry(cle.clone()).or_default().demander(*r, maintenant);
            self.presence.regler(cle, *r);
        }
        for s in self.sessions() {
            if let Some(r) = c.pistes.get(&s.qui.cle) { ok &= s.regler(*r).is_ok() }
        }
        ok
    }

    fn relire_modifies(&mut self) -> bool {
        let mut ok = self.general.as_mut().is_none_or(|g| g.relire_si_modifie().is_ok());
        for s in self.sessions() { ok &= s.relire_si_modifie().is_ok() }
        self.annuler_consignes();
        ok
    }

    /// Un changement fait hors d'Obsidia, sur n'importe quelle session, l'emporte sur nos demandes.
    fn annuler_consignes(&mut self) {
        for s in self.sorties.iter_mut().flat_map(|s| &mut s.sessions) {
            let change = s.prendre_externe();
            if let Some(c) = self.consignes.get_mut(&s.qui.cle) { c.annuler(change) }
        }
    }

    /// Remet sorties, volume général et sessions en accord avec Windows. Faux si une partie n'a pas
    /// pu être ouverte et mérite un nouvel essai.
    fn synchroniser(&mut self, relire_nom: bool) -> Result<bool> {
        let mut complet = true;
        if self.enumerateur.is_none() { self.enumerateur = Some(Enumerateur::ouvrir(&self.partage)?) }
        let Some(enumerateur) = &self.enumerateur else { return Ok(false) };

        let presentes = enumerateur.sorties()?;
        self.sorties.retain(|s| presentes.iter().any(|(id, _)| *id == s.id));
        for (id, d) in &presentes {
            if self.sorties.iter().any(|s| s.id == *id) { continue }
            match Sortie::ouvrir(&self.partage, id.clone(), d) {
                Ok(s) => self.sorties.push(s),
                Err(_) => complet = false,
            }
        }

        match enumerateur.par_defaut() {
            Ok((id, d)) => {
                let meme = match &mut self.general {
                    Some(g) if g.id == id => {
                        if relire_nom { g.nom = nom_sortie(&d) }
                        g.relire().is_ok()
                    }
                    _ => false,
                };
                if !meme {
                    // Autre sortie, autre volume : l'ancienne demande ne la concerne pas.
                    self.consigne_generale = Consigne::default();
                    self.general = VolumeGeneral::ouvrir(&self.partage, id, &d).ok();
                    complet &= self.general.is_some();
                }
            }
            Err(e) => {
                self.general = None;
                self.consigne_generale = Consigne::default();
                if e.code() != ERROR_NOT_FOUND.to_hresult() { return Err(e) }
            }
        }
        self.erreur = if self.general.is_some() { None } else if presentes.is_empty() { Some(AUCUNE_SORTIE) } else { Some(SERVICE_MUET) };

        self.sorties.iter_mut().for_each(Sortie::rafraichir);
        self.annuler_consignes();
        let vivantes: HashSet<String> = self.sessions().map(|s| s.qui.cle.clone()).collect();
        let maintenant = Instant::now();
        let (partage, noms, consignes, presence) = (&self.partage, &mut self.noms, &self.consignes, &self.presence);
        self.sorties.retain_mut(|sortie| {
            // Une session qui apparaît reçoit, une seule fois, la dernière demande de l'utilisateur ;
            // à défaut, si l'application vient d'être relancée, le niveau qu'elle avait.
            let r = sortie.decouvrir(partage, noms, |s| {
                let cle = &s.qui.cle;
                if !partage.autorise(Some(cle)) { return }
                let demande = consignes.get(cle).map(Consigne::reglage).unwrap_or_default();
                let ancien = if vivantes.contains(cle) { Reglage::default() } else { presence.dernier(cle, maintenant) };
                _ = s.aligner(demande.ou(ancien));
            });
            complet &= r.is_ok();
            r.is_ok()
        });
        for s in self.sorties.iter().flat_map(|s| &s.sessions) {
            if let Some(exe) = &s.qui.exe {
                if self.icones_demandees.insert(s.qui.cle.clone()) {
                    _ = self.icones.send(Demande { cle: s.qui.cle.clone(), exe: exe.clone(), paquet: s.qui.paquet.clone() });
                }
            }
        }
        Ok(complet)
    }

    fn fermer(&mut self) {
        self.sorties.clear();
        self.general = None;
        self.enumerateur = None;
        self.consigne_generale = Consigne::default();
        self.erreur = Some(SERVICE_MUET);
    }

    fn lire_cretes(&mut self, maintenant: Instant) {
        if !self.sessions().any(|s| s.active()) {
            if let Some(g) = &mut self.general { g.crete = 0.0 }
            self.dernier_son = None;
            return;
        }
        if maintenant < self.cretes { return }
        let mut max = 0f32;
        for s in self.sessions() { s.lire_crete(); max = max.max(s.crete()) }
        if let Some(g) = &mut self.general { g.lire_crete(); max = max.max(g.crete) }
        if max > 0.0 { self.dernier_son = Some(maintenant) }
        let du_son = self.dernier_son.is_some_and(|t| maintenant - t < FIN_DU_SON);
        self.cretes = maintenant + if du_son { CRETES } else { CRETES_SILENCE };
    }

    /// Publie l'état et renvoie le moment du prochain travail sans signal.
    fn publier(&mut self, maintenant: Instant, reveil_du: bool) -> Instant {
        let mut echeance = self.relecture;
        let mut avancer = |e: Option<Instant>| if let Some(e) = e { echeance = echeance.min(e) };
        let mut pistes = regrouper(self.sorties.iter().flat_map(|s| {
            let defaut = self.general.as_ref().is_some_and(|g| g.id == s.id);
            s.sessions.iter().map(move |x| x.lue(defaut))
        }));
        if pistes.iter().any(|p| p.active) { avancer(Some(self.cretes)) }
        for p in &mut pistes {
            if let Some(c) = self.consignes.get(&p.cle) {
                let (n, e) = c.resoudre(p.niveau, maintenant);
                p.niveau = n;
                avancer(e);
            }
        }
        avancer(self.presence.completer(&mut pistes, maintenant));
        let consigne = &self.consigne_generale;
        let general = self.general.as_ref().map(|g| {
            let (niveau, e) = consigne.resoudre(g.niveau, maintenant);
            avancer(e);
            General { peripherique: g.nom.clone(), niveau, crete: g.crete }
        });
        self.partage.publier(Etat { general, pistes, erreur: self.erreur.map(str::to_owned) }, reveil_du);
        echeance
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commun::{ma_cle, Flux};
    use obsidia_core::Commande;

    /// Temps CPU de ce thread.
    fn cpu() -> Duration {
        use windows::Win32::{Foundation::FILETIME, System::Threading::{GetCurrentThread, GetThreadTimes}};
        let mut t = [FILETIME::default(); 4];
        let [a, b, noyau, util] = &mut t;
        unsafe { GetThreadTimes(GetCurrentThread(), a, b, noyau, util).unwrap() };
        Duration::from_nanos(t[2..].iter().map(|f| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) * 100).sum())
    }

    /// Moteur piloté à la main, qui ne peut écrire que sur la session de ce processus de test.
    fn moteur(seule_cle: &str) -> Moteur {
        Moteur::new(Arc::new(Partage::new(Box::new(|| {}), Some(seule_cle.into()))), std::sync::mpsc::channel().0)
    }

    #[test]
    fn commande_egale_a_une_lecture_perimee() {
        let _mta = Mta::entrer().unwrap();
        let Some(f) = Flux::essayer(0xE1) else { return };
        let cle = ma_cle();
        let mut m = moteur(&cle);
        m.tour(Boite::default());
        let demander = |m: &mut Moteur, v| {
            m.partage.envoyer(Commande::Volume { cle: cle.clone(), volume: v });
            let b = m.partage.attendre(Instant::now());
            assert!(!b.commandes.est_vide());
            m.tour(b);
        };
        demander(&mut m, 0.5);
        assert_eq!(f.volume(), 0.5);
        // Changement extérieur dont la notification n'a pas encore été traitée.
        f.regler_dehors(0.9, true);
        m.partage.envoyer(Commande::Muet { cle: cle.clone(), muet: false });
        demander(&mut m, 0.5);
        assert_eq!((f.volume(), f.muet()), (0.5, false));
    }

    /// Arrêt du service simulé : on ferme et rouvre nos propres objets, en lecture seule.
    #[test]
    fn arret_du_service_tout_est_rouvert() {
        let _mta = Mta::entrer().unwrap();
        if Flux::essayer(0xE2).is_none() { return }
        let mut m = moteur("");
        m.tour(Boite::default());
        assert!(m.enumerateur.is_some() && !m.sorties.is_empty());
        let avant = Instant::now();
        m.tour(Boite { rouvrir: true, ..Default::default() });
        assert!(m.enumerateur.is_none() && m.sorties.is_empty() && m.general.is_none());
        assert_eq!(m.partage.etat().erreur.as_deref(), Some(SERVICE_MUET));
        assert!(m.relecture >= avant + REPRISE);
        // Les autres notifications de l'arrêt ne rouvrent rien trop tôt.
        let echeance = m.tour(Boite { topologie: true, sessions: true, ..Default::default() });
        assert!(m.sorties.is_empty() && echeance <= m.pause);
        // Fin de la pause.
        m.pause = Instant::now();
        m.relecture = m.pause;
        m.tour(Boite::default());
        assert!(m.enumerateur.is_some() && !m.sorties.is_empty());
        assert_eq!(m.partage.etat().erreur, None);
    }

    /// Mesure en lecture seule, à lancer à la main : `cargo test --release -- --ignored --nocapture cout`.
    #[test]
    #[ignore = "mesure"]
    fn cout() {
        let partage = Arc::new(Partage::new(Box::new(|| {}), Some(String::new())));
        let _mta = Mta::entrer().unwrap();
        let mut m = Moteur::new(partage.clone(), std::sync::mpsc::channel().0);
        let t = Instant::now();
        m.synchroniser(true).unwrap();
        println!("première lecture : {:?}, {} sessions", t.elapsed(), m.sessions().count());
        let mesurer = |nom: &str, n: u32, f: &mut dyn FnMut()| {
            let (t, c) = (Instant::now(), cpu());
            for _ in 0..n { f() }
            println!("{nom} : durée {:?}, CPU {:?}", t.elapsed() / n, (cpu() - c) / n);
        };
        mesurer("relecture périodique", 100, &mut || { m.synchroniser(false).unwrap(); });
        mesurer("crêtes", 2000, &mut || { m.cretes = Instant::now(); m.lire_cretes(Instant::now()) });
        mesurer("publication", 200, &mut || { m.publier(Instant::now(), false); });
        // La vraie boucle, sans relecture : cadence des crêtes selon le son en cours.
        let (debut, mut lectures, mut echeance) = (Instant::now(), 0, Instant::now());
        m.relecture = debut + Duration::from_secs(60);
        while debut.elapsed() < Duration::from_secs(4) {
            partage.attendre(echeance);
            let avant = m.cretes;
            m.lire_cretes(Instant::now());
            lectures += (m.cretes != avant) as u32;
            echeance = m.publier(Instant::now(), false).min(debut + Duration::from_secs(4));
        }
        println!("cadence : {} lectures/s, du son : {}", lectures / 4, m.dernier_son.is_some());
    }
}
