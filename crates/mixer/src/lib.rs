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
    pub fn demarrer(reveil: impl Fn() + Send + Sync + 'static) -> Self {
        let partage = Arc::new(Partage::new(Box::new(reveil)));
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
