pub mod params;
pub use params::{AtomicF32, Params, VoicePreset, VoiceSettings, PRESETS};

/// Transformateur de voix mono temps reel (STUB, a implementer).
/// Contrat : `new` peut allouer ; `process` ne doit ni allouer, ni bloquer, ni paniquer,
/// accepte toute taille de bloc et produit des echantillons finis dans [-1, 1].
pub struct VoiceProcessor { _sample_rate: f32 }
impl VoiceProcessor {
    pub fn new(sample_rate: f32) -> Self { Self { _sample_rate: sample_rate } }
    pub fn process(&mut self, _block: &mut [f32], _params: &Params) {}
    pub fn latency_samples(&self) -> usize { 0 }
    pub fn reset(&mut self) {}
}
