//! Types communs et profils. Aucun appel Windows ici.
pub mod profils;
pub use profils::{Profil, Profils, Stockage};

/// Volume (0.0..=1.0) et sourdine d'une piste.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Niveau { pub volume: f32, pub muet: bool }

/// Une application, toutes ses sessions audio regroupées.
#[derive(Clone, Debug, PartialEq)]
pub struct Piste {
    /// Clé stable : nom de l'exe en minuscules ("discord.exe"), ou CLE_SYSTEME.
    pub cle: String,
    pub nom: String,
    pub exe: Option<std::path::PathBuf>,
    pub niveau: Niveau,
    /// Crête instantanée 0.0..=1.0
    pub crete: f32,
    /// true si l'application joue du son en ce moment
    pub active: bool,
}
pub const CLE_SYSTEME: &str = "#systeme";

/// Volume général de la sortie par défaut.
#[derive(Clone, Debug, PartialEq)]
pub struct General { pub peripherique: String, pub niveau: Niveau, pub crete: f32 }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Etat {
    pub general: Option<General>,
    /// Ordre stable entre deux lectures.
    pub pistes: Vec<Piste>,
    /// Message en français prêt à afficher.
    pub erreur: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Commande {
    Volume { cle: String, volume: f32 },
    Muet { cle: String, muet: bool },
    VolumeGeneral(f32),
    MuetGeneral(bool),
}
