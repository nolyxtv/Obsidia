//! Moteur audio (STUB, signatures publiques figees).
use std::sync::Arc;
use obsidia_dsp::Params;

#[derive(Clone, Debug, PartialEq)]
pub struct DeviceInfo {
    /// Identifiant stable, a sauvegarder.
    pub id: String,
    pub name: String,
    pub is_default: bool,
    /// Cable audio virtuel (VB-CABLE, VoiceMeeter...)
    pub is_virtual: bool,
}

/// Message deja lisible en francais pour l'utilisateur.
#[derive(Clone, Debug)]
pub struct AudioError(pub String);
impl std::fmt::Display for AudioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.0) }
}
impl std::error::Error for AudioError {}

pub fn list_inputs() -> Result<Vec<DeviceInfo>, AudioError> { Ok(vec![]) }
pub fn list_outputs() -> Result<Vec<DeviceInfo>, AudioError> { Ok(vec![]) }

/// None = peripherique Windows par defaut.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EngineConfig { pub input_id: Option<String>, pub output_id: Option<String> }

#[derive(Clone, Copy, Debug, Default)]
pub struct Meters { pub input_peak: f32, pub output_peak: f32, pub latency_ms: f32, pub dropouts: u64 }

/// Direct micro -> voix -> sortie. S'arrete au Drop.
pub struct Engine;
impl Engine {
    pub fn start(_c: &EngineConfig, _p: Arc<Params>) -> Result<Self, AudioError> { Ok(Self) }
    pub fn meters(&self) -> Meters { Meters::default() }
    /// Some(message) si un peripherique a disparu ou si le flux a echoue.
    pub fn error(&self) -> Option<String> { None }
}

#[derive(Clone, Debug, PartialEq)]
pub enum TestState { Recording { progress: f32 }, Playing { progress: f32 }, Done, Failed(String) }

/// Essai sans larsen : enregistre `seconds` s, puis rejoue la voix transformee.
/// Audio en memoire seulement. S'arrete au Drop.
pub struct VoiceTest;
impl VoiceTest {
    pub fn start(_c: &EngineConfig, _p: Arc<Params>, _seconds: f32) -> Result<Self, AudioError> { Ok(Self) }
    /// Appele a chaque frame par l'interface ; ne bloque jamais.
    pub fn poll(&mut self) -> TestState { TestState::Done }
    pub fn input_peak(&self) -> f32 { 0.0 }
}
