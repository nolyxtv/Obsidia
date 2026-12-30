//! STUB, signatures figées.
use crate::{Commande, Etat, Niveau};
use std::{collections::BTreeMap, path::PathBuf};

/// Le volume général n'est jamais enregistré dans un profil.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Profil { pub nom: String, pub niveaux: BTreeMap<String, Niveau> }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profils { liste: Vec<Profil>, actif: Option<usize>, vues: Vec<String> }
impl Profils {
    pub fn liste(&self) -> &[Profil] { &self.liste }
    pub fn actif(&self) -> Option<usize> { self.actif }
    /// Crée un profil à partir des pistes présentes et l'active.
    pub fn creer(&mut self, _nom: &str, _etat: &Etat) -> Result<usize, String> { Ok(0) }
    /// Remplace les niveaux des pistes présentes, garde ceux des absentes.
    pub fn mettre_a_jour(&mut self, _i: usize, _etat: &Etat) -> Result<(), String> { Ok(()) }
    pub fn renommer(&mut self, _i: usize, _nom: &str) -> Result<(), String> { Ok(()) }
    pub fn supprimer(&mut self, _i: usize) {}
    /// Active un profil et rend les commandes à envoyer. Les pistes hors profil ne bougent pas.
    pub fn activer(&mut self, _i: usize, _etat: &Etat) -> Vec<Commande> { vec![] }
    pub fn desactiver(&mut self) { self.actif = None; }
    /// À appeler à chaque nouvel état : règle UNE fois chaque application qui vient
    /// d'apparaître selon le profil actif, sans jamais écraser un réglage manuel ensuite.
    pub fn suivre(&mut self, _etat: &Etat) -> Vec<Commande> { vec![] }
    /// true si une piste présente diffère du profil actif.
    pub fn modifie(&self, _etat: &Etat) -> bool { false }
}

/// Fichier `data/profils.json` à côté de l'exe.
pub struct Stockage(Option<PathBuf>);
impl Stockage {
    pub fn a_cote_de_l_exe() -> Self { Self(None) }
    pub fn dans(dossier: PathBuf) -> Self { Self(Some(dossier)) }
    pub fn aucun() -> Self { Self(None) }
    /// Ne panique jamais ; le second élément est un avertissement éventuel en français.
    pub fn charger(&self) -> (Profils, Option<String>) { let _ = &self.0; (Profils::default(), None) }
    pub fn enregistrer(&self, _p: &Profils) -> Result<(), String> { Ok(()) }
}
