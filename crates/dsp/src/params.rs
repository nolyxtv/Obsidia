//! Reglages partages sans verrou entre l'interface et le thread audio.
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

/// f32 atomique : jamais bloquant, utilisable depuis un callback audio.
pub struct AtomicF32(AtomicU32);
impl AtomicF32 {
    pub fn new(v: f32) -> Self { Self(AtomicU32::new(v.to_bits())) }
    pub fn get(&self) -> f32 { f32::from_bits(self.0.load(Relaxed)) }
    pub fn set(&self, v: f32) { self.0.store(v.to_bits(), Relaxed) }
}

/// Valeurs simples d'une voix (copie immuable).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoiceSettings {
    /// Hauteur en demi-tons, -12.0..=12.0
    pub pitch: f32,
    /// Echelle des formants, 0.6..=1.4 (1.0 = inchange, < 1 = plus massif)
    pub formant: f32,
    /// Couleur du masque (resonances), 0..=1
    pub mask: f32,
    /// Saturation / grain, 0..=1
    pub grit: f32,
    /// Souffle synthetique dans les silences, 0..=1
    pub breath: f32,
    /// Espace / reverberation courte, 0..=1
    pub room: f32,
}

pub struct VoicePreset {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub settings: VoiceSettings,
}

/// Premiere voix : MORVAX, personnage original.
pub const PRESETS: &[VoicePreset] = &[VoicePreset {
    id: "morvax",
    name: "MORVAX",
    description: "Seigneur de la forge noire",
    settings: VoiceSettings { pitch: -5.0, formant: 0.84, mask: 0.55, grit: 0.25, breath: 0.35, room: 0.2 },
}];

pub struct Params {
    pub pitch: AtomicF32,
    pub formant: AtomicF32,
    pub mask: AtomicF32,
    pub grit: AtomicF32,
    pub breath: AtomicF32,
    pub room: AtomicF32,
    /// Seuil du noise gate en dBFS, -80.0..=-20.0
    pub gate_db: AtomicF32,
    /// Gains en dB, -24.0..=24.0
    pub input_gain_db: AtomicF32,
    pub output_gain_db: AtomicF32,
    /// true = voix naturelle (effet coupe, latence identique)
    pub bypass: AtomicBool,
    /// true = sortie silencieuse
    pub mute: AtomicBool,
}
impl Params {
    pub fn new(s: VoiceSettings) -> Self {
        let f = AtomicF32::new;
        Self {
            pitch: f(s.pitch), formant: f(s.formant), mask: f(s.mask), grit: f(s.grit),
            breath: f(s.breath), room: f(s.room),
            gate_db: f(-50.0), input_gain_db: f(0.0), output_gain_db: f(0.0),
            bypass: AtomicBool::new(false), mute: AtomicBool::new(false),
        }
    }
    pub fn apply(&self, s: VoiceSettings) {
        self.pitch.set(s.pitch); self.formant.set(s.formant); self.mask.set(s.mask);
        self.grit.set(s.grit); self.breath.set(s.breath); self.room.set(s.room);
    }
    pub fn voice(&self) -> VoiceSettings {
        VoiceSettings { pitch: self.pitch.get(), formant: self.formant.get(), mask: self.mask.get(),
            grit: self.grit.get(), breath: self.breath.get(), room: self.room.get() }
    }
}
impl Default for Params { fn default() -> Self { Self::new(PRESETS[0].settings) } }
