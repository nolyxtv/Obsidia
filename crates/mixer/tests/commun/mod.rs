//! Flux silencieux de ce processus : la seule chose sur laquelle les essais ont le droit d'écrire.
//! NOPERSIST : Windows n'en mémorise pas le volume.
#![allow(dead_code)]
use obsidia_core::{Etat, Piste};
use std::time::{Duration, Instant};
use windows::core::{Result, GUID};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

pub fn ma_cle() -> String { std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().to_lowercase() }

/// Sorties actives autres que celle par défaut.
pub fn autres_sorties() -> Vec<IMMDevice> {
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
        let id = |d: &IMMDevice| { let p = d.GetId().unwrap(); let s = p.to_string().unwrap(); CoTaskMemFree(Some(p.0.cast_const().cast())); s };
        let defaut = e.GetDefaultAudioEndpoint(eRender, eConsole).map(|d| id(&d)).unwrap_or_default();
        let l = e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE).unwrap();
        (0..l.GetCount().unwrap()).filter_map(|i| l.Item(i).ok()).filter(|d| id(d) != defaut).collect()
    }
}

pub struct Flux { client: IAudioClient, pub volume: ISimpleAudioVolume }

impl Flux {
    /// Sur la sortie par défaut ; None, avec un message, si la machine n'a pas de son.
    pub fn essayer(session: u128) -> Option<Self> {
        Self::ouvrir(session).inspect_err(|e| println!("NON VÉRIFIÉ : pas de sortie audio utilisable ({e})")).ok()
    }
    pub fn ouvrir(session: u128) -> Result<Self> {
        unsafe {
            let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            Self::sur(&e.GetDefaultAudioEndpoint(eRender, eConsole)?, session)
        }
    }
    pub fn sur(sortie: &IMMDevice, session: u128) -> Result<Self> {
        unsafe {
            let client: IAudioClient = sortie.Activate(CLSCTX_ALL, None)?;
            let format = client.GetMixFormat()?;
            let guid = GUID::from_u128(session);
            let r = client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_NOPERSIST, 10_000_000, 0, format, Some(&guid));
            CoTaskMemFree(Some(format.cast_const().cast()));
            r?;
            let rendu: IAudioRenderClient = client.GetService()?;
            let n = client.GetBufferSize()?;
            rendu.GetBuffer(n)?;
            rendu.ReleaseBuffer(n, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)?;
            let volume = client.GetService()?;
            client.Start()?;
            Ok(Self { client, volume })
        }
    }
    pub fn volume(&self) -> f32 { unsafe { self.volume.GetMasterVolume().unwrap() } }
    pub fn muet(&self) -> bool { unsafe { self.volume.GetMute().unwrap().as_bool() } }
    /// Comme le ferait le mélangeur Windows : sans la signature d'Obsidia.
    pub fn regler_dehors(&self, volume: f32, muet: bool) {
        unsafe {
            self.volume.SetMasterVolume(volume, std::ptr::null()).unwrap();
            self.volume.SetMute(muet, std::ptr::null()).unwrap();
        }
    }
}
impl Drop for Flux {
    fn drop(&mut self) { unsafe { _ = self.client.Stop() } }
}

pub fn attendre(quoi: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(8), "délai dépassé : {quoi}");
        std::thread::sleep(Duration::from_millis(2));
    }
    println!("{quoi} : {:?}", t.elapsed());
}

pub fn piste(e: &Etat, cle: &str) -> Option<Piste> { e.pistes.iter().find(|p| p.cle == cle).cloned() }
