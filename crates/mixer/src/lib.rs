//! STUB, signatures figées. Le travail Windows se fait dans un thread dédié.
use obsidia_core::{Commande, Etat};

/// Icône RGBA 8 bits non prémultipliée.
#[derive(Clone, Debug, PartialEq)]
pub struct Icone { pub largeur: u32, pub hauteur: u32, pub rgba: Vec<u8> }

/// S'arrête au Drop.
pub struct Mixeur;
impl Mixeur {
    /// `reveil` est appelé quand l'état change (l'interface y demande un nouveau rendu).
    pub fn demarrer(_reveil: impl Fn() + Send + Sync + 'static) -> Self { Self }
    /// Dernier état connu, sans jamais bloquer longtemps.
    pub fn etat(&self) -> Etat { Etat::default() }
    /// Envoi asynchrone, valeurs bornées.
    pub fn envoyer(&self, _c: Commande) {}
    /// Icône de l'application ; None tant qu'elle n'est pas prête ou si elle n'existe pas.
    pub fn icone(&self, _cle: &str) -> Option<Icone> { None }
}
