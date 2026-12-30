//! Moteur audio d'Obsidia : volume de chaque application et volume général.
//!
//! Tout le travail COM se fait dans un thread dédié (MTA). L'interface ne fait que lire le
//! dernier état publié et déposer des commandes : elle n'attend jamais un appel Windows.
//!
//! - `logique` : règles pures (regroupement, bornes, fusion, réconciliation), testées sans Windows.
//! - `partage` : ce que l'interface, le moteur et les notifications Windows ont en commun.
//! - `com` : sorties, sessions et volume général.
//! - `moteur` : boucle du thread dédié.
//! - `processus`, `icones` : identité et icône des exécutables.
mod com;
mod icones;
mod logique;
mod moteur;
mod partage;
mod processus;
#[cfg(test)]
#[path = "../tests/commun/mod.rs"]
mod commun;

use obsidia_core::{Commande, Etat};
use partage::Partage;
use std::sync::Arc;
use std::time::Duration;

/// Icône RGBA 8 bits non prémultipliée.
#[derive(Clone, Debug, PartialEq)]
pub struct Icone { pub largeur: u32, pub hauteur: u32, pub rgba: Vec<u8> }

/// Durée maximale d'attente des threads au Drop ; au-delà ils finissent seuls.
const ATTENTE_ARRET: Duration = Duration::from_secs(1);

/// S'arrête au Drop.
pub struct Mixeur { partage: Arc<Partage> }

impl Mixeur {
    /// `reveil` est appelé quand l'état change (l'interface y demande un nouveau rendu).
    /// Il est toujours appelé depuis un thread du moteur, sans aucun verrou tenu.
    pub fn demarrer(reveil: impl Fn() + Send + Sync + 'static) -> Self { Self::lancer(Box::new(reveil), None) }

    /// Pour les essais sur une vraie machine : n'écrit jamais ailleurs que sur `seule_cle`, même
    /// de lui-même. Une clé vide donne un moteur en lecture seule.
    #[doc(hidden)]
    pub fn demarrer_limite(reveil: impl Fn() + Send + Sync + 'static, seule_cle: &str) -> Self {
        Self::lancer(Box::new(reveil), Some(seule_cle.into()))
    }

    fn lancer(reveil: Box<dyn Fn() + Send + Sync>, seule_cle: Option<String>) -> Self {
        let partage = Arc::new(Partage::new(reveil, seule_cle));
        moteur::lancer(&partage);
        Self { partage }
    }
    /// Dernier état connu, sans jamais bloquer longtemps.
    pub fn etat(&self) -> Etat { self.partage.etat() }
    /// Envoi asynchrone, valeurs bornées. NaN et clés inconnues sont ignorés.
    /// `etat()` reflète la commande dès le retour de cette fonction.
    pub fn envoyer(&self, c: Commande) { self.partage.envoyer(c) }
    /// Icône de l'application ; None tant qu'elle n'est pas prête ou si elle n'existe pas.
    pub fn icone(&self, cle: &str) -> Option<Icone> { self.partage.icone(cle) }
}

impl Drop for Mixeur {
    fn drop(&mut self) { self.partage.arreter(ATTENTE_ARRET); }
}
