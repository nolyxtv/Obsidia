//! Données communes à l'interface, au moteur et aux notifications Windows.
//!
//! Ordre des verrous : `etat` puis `boite`. Aucun appel COM ni `reveil` n'a lieu sous un verrou.
use crate::logique::Commandes;
use crate::Icone;
use obsidia_core::{Commande, Etat};
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Verrouille même si un autre thread a paniqué : les données restent toujours cohérentes.
pub fn verrou<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

/// Ce qui attend le moteur.
#[derive(Default)]
pub struct Boite {
    pub commandes: Commandes,
    /// Sortie branchée, débranchée, renommée, ou sortie par défaut changée.
    pub topologie: bool,
    /// Session créée ou terminée.
    pub sessions: bool,
    /// Le service audio s'arrête : plus aucun objet COM n'est fiable.
    pub rouvrir: bool,
    /// Volume, sourdine ou activité modifiés.
    pub niveaux: bool,
    /// `envoyer` a déjà modifié l'état visible : il reste à prévenir l'interface.
    pub reveil_du: bool,
}

impl Boite {
    fn est_vide(&self) -> bool {
        !(self.topologie || self.sessions || self.rouvrir || self.niveaux || self.reveil_du) && self.commandes.est_vide()
    }
}

pub struct Partage {
    etat: Mutex<Arc<Etat>>,
    boite: Mutex<Boite>,
    cloche: Condvar,
    icones: Mutex<HashMap<String, Arc<Icone>>>,
    reveil: Box<dyn Fn() + Send + Sync>,
    /// Seule piste sur laquelle on a le droit d'écrire, pour les essais ; None = aucune limite.
    seule_cle: Option<String>,
    arret: AtomicBool,
    vivants: Mutex<usize>,
    fin: Condvar,
}

/// Compte un thread du moteur comme vivant jusqu'à sa destruction.
pub struct Vivant(Arc<Partage>);
impl Vivant {
    pub fn new(p: &Arc<Partage>) -> Self {
        *verrou(&p.vivants) += 1;
        Self(p.clone())
    }
}
impl Drop for Vivant {
    fn drop(&mut self) {
        *verrou(&self.0.vivants) -= 1;
        self.0.fin.notify_all();
    }
}

impl Partage {
    pub fn new(reveil: Box<dyn Fn() + Send + Sync>, seule_cle: Option<String>) -> Self {
        Self {
            etat: Default::default(), boite: Default::default(), cloche: Condvar::new(), icones: Default::default(),
            reveil, seule_cle, arret: AtomicBool::new(false), vivants: Mutex::new(0), fin: Condvar::new(),
        }
    }

    pub fn etat(&self) -> Etat {
        let e = verrou(&self.etat).clone();
        Arc::unwrap_or_clone(e)
    }

    pub fn icone(&self, cle: &str) -> Option<Icone> {
        let i = verrou(&self.icones).get(cle).cloned();
        i.map(Arc::unwrap_or_clone)
    }

    pub fn ranger_icone(&self, cle: String, icone: Icone) {
        verrou(&self.icones).insert(cle, Arc::new(icone));
        self.reveiller();
    }

    /// Peut-on écrire sur cette piste (None : volume général) ?
    pub fn autorise(&self, cle: Option<&str>) -> bool { self.seule_cle.is_none() || self.seule_cle.as_deref() == cle }

    pub fn envoyer(&self, c: Commande) {
        let cle = match &c {
            Commande::Volume { cle, .. } | Commande::Muet { cle, .. } => Some(cle.as_str()),
            Commande::VolumeGeneral(_) | Commande::MuetGeneral(_) => None,
        };
        if !self.autorise(cle) { return }
        let mut etat = verrou(&self.etat);
        let mut boite = verrou(&self.boite);
        let Some(change) = boite.commandes.accepter(c, Arc::make_mut(&mut etat)) else { return };
        boite.reveil_du |= change;
        drop(boite);
        drop(etat);
        self.cloche.notify_one();
    }

    /// Publie un état relu, recouvert par les commandes arrivées entre-temps.
    pub fn publier(&self, mut nouveau: Etat, reveil_du: bool) {
        let mut etat = verrou(&self.etat);
        verrou(&self.boite).commandes.recouvrir(&mut nouveau);
        let change = **etat != nouveau;
        if change { *etat = Arc::new(nouveau) }
        drop(etat);
        if change || reveil_du { self.reveiller() }
    }

    fn reveiller(&self) {
        if !self.arrete() {
            // Une panique de l'interface ne doit pas tuer le moteur.
            _ = catch_unwind(AssertUnwindSafe(&self.reveil));
        }
    }

    pub fn signaler(&self, marquer: impl FnOnce(&mut Boite)) {
        marquer(&mut verrou(&self.boite));
        self.cloche.notify_one();
    }

    /// Dort jusqu'à un signal ou l'échéance, puis vide la boîte.
    pub fn attendre(&self, echeance: Instant) -> Boite {
        let mut b = verrou(&self.boite);
        while b.est_vide() && !self.arrete() {
            let reste = echeance.saturating_duration_since(Instant::now());
            if reste.is_zero() { break }
            b = self.cloche.wait_timeout(b, reste).unwrap_or_else(|e| e.into_inner()).0;
        }
        std::mem::take(&mut *b)
    }

    pub fn arrete(&self) -> bool { self.arret.load(Ordering::SeqCst) }

    pub fn arreter(&self, delai: Duration) {
        // Sous le verrou : le moteur ne peut pas s'endormir entre son test et la notification.
        self.signaler(|_| self.arret.store(true, Ordering::SeqCst));
        let vivants = verrou(&self.vivants);
        _ = self.fin.wait_timeout_while(vivants, delai, |n| *n > 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use obsidia_core::{General, Niveau};
    use std::sync::atomic::AtomicUsize;

    fn etat(volume: f32) -> Etat {
        Etat { general: Some(General { peripherique: "x".into(), niveau: Niveau { volume, muet: false }, crete: 0.0 }), ..Default::default() }
    }
    fn volume(p: &Partage) -> f32 { p.etat().general.unwrap().niveau.volume }

    #[test]
    fn publication_et_reveils() {
        let n = Arc::new(AtomicUsize::new(0));
        let p = Arc::new(Partage::new(Box::new({ let n = n.clone(); move || { n.fetch_add(1, Ordering::SeqCst); } }), None));
        p.publier(etat(0.5), false);
        p.publier(etat(0.5), false);
        assert_eq!(n.load(Ordering::SeqCst), 1);
        // La commande est visible aussitôt et résiste à une relecture plus ancienne.
        p.envoyer(Commande::VolumeGeneral(0.2));
        assert_eq!(volume(&p), 0.2);
        p.publier(etat(0.5), false);
        assert_eq!(volume(&p), 0.2);
        let b = p.attendre(Instant::now());
        assert!(b.reveil_du);
        assert_eq!(b.commandes.general.volume, Some(0.2));
        p.publier(etat(0.2), b.reveil_du);
        assert_eq!(n.load(Ordering::SeqCst), 2);
        p.arreter(Duration::ZERO);
        p.publier(etat(0.9), false);
        assert_eq!(n.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn essais_limites_a_une_piste() {
        let p = Partage::new(Box::new(|| {}), Some("essai.exe".into()));
        p.publier(etat(0.5), false);
        p.envoyer(Commande::VolumeGeneral(0.1));
        assert_eq!(volume(&p), 0.5);
        assert!(p.autorise(Some("essai.exe")) && !p.autorise(Some("chrome.exe")) && !p.autorise(None));
    }

    #[test]
    fn verrou_empoisonne_et_reveil_qui_panique() {
        let p = Arc::new(Partage::new(Box::new(|| panic!("interface")), None));
        p.publier(etat(0.5), false);
        for _ in 0..2 {
            let q = p.clone();
            _ = std::thread::spawn(move || { let _a = q.etat.lock(); let _b = q.boite.lock(); let _c = q.icones.lock(); panic!("empoisonne") }).join();
        }
        assert!(p.etat.is_poisoned() && p.boite.is_poisoned() && p.icones.is_poisoned());
        p.envoyer(Commande::VolumeGeneral(0.1));
        assert_eq!(volume(&p), 0.1);
        assert_eq!(p.icone("x"), None);
    }
}
