//! Objets COM de Core Audio. Tout vit et meurt dans le thread du moteur ; seules les
//! notifications arrivent d'autres threads, et elles se contentent de lever un drapeau.
use crate::logique::{borner, borner_crete, proches, Ecriture, Reglage, SessionLue};
use crate::partage::{Boite, Partage};
use crate::processus::{Identite, Noms};
use obsidia_core::Niveau;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::SeqCst};
use std::sync::Arc;
use windows::core::{implement, Interface, Ref, Result, BOOL, GUID, PCWSTR, PWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{PROPERTYKEY, S_OK};
use windows::Win32::Media::Audio::Endpoints::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

/// Signe nos propres changements, pour les distinguer de ceux du mélangeur Windows.
const ORIGINE: GUID = GUID::from_u128(0x6f1b7c52_9d0e_4c1b_a3a5_0b51d1a0c0de);

unsafe fn vient_de_nous(contexte: *const GUID) -> bool { !contexte.is_null() && *contexte == ORIGINE }

unsafe fn texte(p: PWSTR) -> String {
    if p.is_null() { return String::new() }
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0.cast_const().cast()));
    s
}

/// COM en MTA pour la durée de vie de la valeur.
pub struct Mta;
impl Mta {
    pub fn entrer() -> Result<Self> { unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().map(|_| Self) } }
}
impl Drop for Mta {
    fn drop(&mut self) { unsafe { CoUninitialize() } }
}

// --- Notifications -------------------------------------------------------------------------

#[implement(IMMNotificationClient)]
struct SuiviSorties(Arc<Partage>);
impl SuiviSorties {
    fn signaler(&self) -> Result<()> { self.0.signaler(|b| b.topologie = true); Ok(()) }
}
impl IMMNotificationClient_Impl for SuiviSorties_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> { self.signaler() }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> { self.signaler() }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> { self.signaler() }
    fn OnDefaultDeviceChanged(&self, flux: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        if flux == eRender { self.signaler() } else { Ok(()) }
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, cle: &PROPERTYKEY) -> Result<()> {
        if *cle == PKEY_Device_FriendlyName { self.signaler() } else { Ok(()) }
    }
}

#[implement(IAudioSessionNotification)]
struct SuiviCreations(Arc<Partage>);
impl IAudioSessionNotification_Impl for SuiviCreations_Impl {
    fn OnSessionCreated(&self, _: Ref<IAudioSessionControl>) -> Result<()> { self.0.signaler(|b| b.sessions = true); Ok(()) }
}

/// L'arrêt du service audio condamne tout ce qui est ouvert ; les autres raisons, une seule session.
fn signaler_deconnexion(b: &mut Boite, raison: AudioSessionDisconnectReason) {
    if raison == DisconnectReasonServerShutdown { b.rouvrir = true } else { b.sessions = true }
}

struct Drapeaux { etat: AtomicI32, niveau_modifie: AtomicBool }

#[implement(IAudioSessionEvents)]
struct SuiviSession { partage: Arc<Partage>, drapeaux: Arc<Drapeaux> }
impl IAudioSessionEvents_Impl for SuiviSession_Impl {
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> { Ok(()) }
    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> { Ok(()) }
    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, contexte: *const GUID) -> Result<()> {
        if !unsafe { vient_de_nous(contexte) } {
            self.drapeaux.niveau_modifie.store(true, SeqCst);
            self.partage.signaler(|b| b.niveaux = true);
        }
        Ok(())
    }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> { Ok(()) }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> { Ok(()) }
    fn OnStateChanged(&self, etat: AudioSessionState) -> Result<()> {
        self.drapeaux.etat.store(etat.0, SeqCst);
        self.partage.signaler(|b| if etat == AudioSessionStateExpired { b.sessions = true } else { b.niveaux = true });
        Ok(())
    }
    fn OnSessionDisconnected(&self, raison: AudioSessionDisconnectReason) -> Result<()> {
        self.drapeaux.etat.store(AudioSessionStateExpired.0, SeqCst);
        self.partage.signaler(|b| signaler_deconnexion(b, raison));
        Ok(())
    }
}

#[implement(IAudioEndpointVolumeCallback)]
struct SuiviGeneral { partage: Arc<Partage>, modifie: Arc<AtomicBool> }
impl IAudioEndpointVolumeCallback_Impl for SuiviGeneral_Impl {
    fn OnNotify(&self, d: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        if d.is_null() || !unsafe { vient_de_nous(&raw const (*d).guidEventContext) } {
            self.modifie.store(true, SeqCst);
            self.partage.signaler(|b| b.niveaux = true);
        }
        Ok(())
    }
}

// --- Sorties -------------------------------------------------------------------------------

pub struct Enumerateur { api: IMMDeviceEnumerator, suivi: IMMNotificationClient }

impl Enumerateur {
    pub fn ouvrir(partage: &Arc<Partage>) -> Result<Self> {
        unsafe {
            let api: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let suivi: IMMNotificationClient = SuiviSorties(partage.clone()).into();
            api.RegisterEndpointNotificationCallback(&suivi)?;
            Ok(Self { api, suivi })
        }
    }

    /// Sorties actives avec leur identifiant. Une sortie qui disparaît pendant la lecture est omise.
    pub fn sorties(&self) -> Result<Vec<(String, IMMDevice)>> {
        unsafe {
            let liste = self.api.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            Ok((0..liste.GetCount()?)
                .filter_map(|i| { let d = liste.Item(i).ok()?; Some((texte(d.GetId().ok()?), d)) })
                .collect())
        }
    }

    pub fn par_defaut(&self) -> Result<(String, IMMDevice)> {
        unsafe {
            let d = self.api.GetDefaultAudioEndpoint(eRender, eConsole)?;
            Ok((texte(d.GetId()?), d))
        }
    }
}
impl Drop for Enumerateur {
    fn drop(&mut self) { unsafe { _ = self.api.UnregisterEndpointNotificationCallback(&self.suivi) } }
}

pub fn nom_sortie(d: &IMMDevice) -> String {
    let nom = unsafe { d.OpenPropertyStore(STGM_READ).and_then(|p| p.GetValue(&PKEY_Device_FriendlyName)) };
    nom.map(|n| n.to_string()).ok().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| "Sortie audio".into())
}

pub struct VolumeGeneral {
    pub id: String,
    pub nom: String,
    pub niveau: Niveau,
    pub crete: f32,
    volume: IAudioEndpointVolume,
    metre: IAudioMeterInformation,
    suivi: IAudioEndpointVolumeCallback,
    modifie: Arc<AtomicBool>,
}

impl VolumeGeneral {
    pub fn ouvrir(partage: &Arc<Partage>, id: String, d: &IMMDevice) -> Result<Self> {
        unsafe {
            let volume: IAudioEndpointVolume = d.Activate(CLSCTX_ALL, None)?;
            let metre = d.Activate(CLSCTX_ALL, None)?;
            let modifie = Arc::new(AtomicBool::new(false));
            let suivi: IAudioEndpointVolumeCallback = SuiviGeneral { partage: partage.clone(), modifie: modifie.clone() }.into();
            let niveau = Self::niveau(&volume)?;
            volume.RegisterControlChangeNotify(&suivi)?;
            let mut g = Self { id, nom: nom_sortie(d), niveau, crete: 0.0, volume, metre, suivi, modifie };
            // Un changement survenu juste avant l'abonnement ne doit pas être perdu.
            g.relire()?;
            Ok(g)
        }
    }

    unsafe fn niveau(v: &IAudioEndpointVolume) -> Result<Niveau> {
        Ok(Niveau { volume: borner(v.GetMasterVolumeLevelScalar()?).unwrap_or(0.0), muet: v.GetMute()?.as_bool() })
    }

    pub fn relire(&mut self) -> Result<()> { self.niveau = unsafe { Self::niveau(&self.volume)? }; Ok(()) }
    pub fn relire_si_modifie(&mut self) -> Result<()> { if self.modifie.swap(false, SeqCst) { self.relire() } else { Ok(()) } }

    pub fn regler(&mut self, r: Reglage) -> Result<()> {
        unsafe {
            for e in r.ecritures() {
                match e {
                    Ecriture::Volume(v) => self.volume.SetMasterVolumeLevelScalar(v, &ORIGINE)?,
                    Ecriture::Muet(m) => self.volume.SetMute(m, &ORIGINE)?,
                }
            }
        }
        self.relire()
    }

    pub fn lire_crete(&mut self) { self.crete = unsafe { self.metre.GetPeakValue() }.map_or(0.0, borner_crete) }
}
impl Drop for VolumeGeneral {
    fn drop(&mut self) { unsafe { _ = self.volume.UnregisterControlChangeNotify(&self.suivi) } }
}

pub struct Sortie {
    pub id: String,
    pub sessions: Vec<Session>,
    api: IAudioSessionManager2,
    suivi: IAudioSessionNotification,
}

impl Sortie {
    pub fn ouvrir(partage: &Arc<Partage>, id: String, d: &IMMDevice) -> Result<Self> {
        unsafe {
            let api: IAudioSessionManager2 = d.Activate(CLSCTX_ALL, None)?;
            let suivi: IAudioSessionNotification = SuiviCreations(partage.clone()).into();
            api.RegisterSessionNotification(&suivi)?;
            Ok(Self { id, sessions: Vec::new(), api, suivi })
        }
    }

    /// Relit les sessions connues et retire les mortes. À faire avant `decouvrir` : une session
    /// rouverte peut reprendre le même identifiant.
    pub fn rafraichir(&mut self) { self.sessions.retain_mut(Session::rafraichir) }

    /// Ajoute les sessions apparues. `nouvelle` est appelé pour chacune, avant qu'elle soit visible.
    pub fn decouvrir(&mut self, partage: &Arc<Partage>, noms: &mut Noms, mut nouvelle: impl FnMut(&mut Session)) -> Result<()> {
        unsafe {
            let liste = self.api.GetSessionEnumerator()?;
            let mut presentes = Vec::new();
            for i in 0..liste.GetCount()? {
                let Ok(c) = liste.GetSession(i).and_then(|c| c.cast::<IAudioSessionControl2>()) else { continue };
                if c.GetState().map_or(true, |e| e == AudioSessionStateExpired) { continue }
                let Ok(id) = c.GetSessionInstanceIdentifier().map(|p| texte(p)) else { continue };
                if !self.sessions.iter().any(|s| s.id == id) {
                    let Ok(mut s) = Session::ouvrir(partage, noms, id.clone(), c) else { continue };
                    nouvelle(&mut s);
                    self.sessions.push(s);
                }
                presentes.push(id);
            }
            self.sessions.retain(|s| presentes.contains(&s.id));
            Ok(())
        }
    }
}
impl Drop for Sortie {
    fn drop(&mut self) { unsafe { _ = self.api.UnregisterSessionNotification(&self.suivi) } }
}

pub struct Session {
    id: String,
    pub qui: Identite,
    niveau: Niveau,
    /// Changements venus de l'extérieur, pas encore pris en compte par le moteur.
    externe: Reglage,
    crete: f32,
    controle: IAudioSessionControl2,
    volume: ISimpleAudioVolume,
    metre: IAudioMeterInformation,
    suivi: IAudioSessionEvents,
    drapeaux: Arc<Drapeaux>,
}

impl Session {
    unsafe fn ouvrir(partage: &Arc<Partage>, noms: &mut Noms, id: String, controle: IAudioSessionControl2) -> Result<Self> {
        let volume: ISimpleAudioVolume = controle.cast()?;
        let metre = controle.cast()?;
        // S_FALSE signifie « non » : seul S_OK désigne les sons système.
        let systeme = controle.IsSystemSoundsSession() == S_OK;
        let qui = noms.identifier(controle.GetProcessId().unwrap_or(0), &id, systeme);
        let drapeaux = Arc::new(Drapeaux { etat: AtomicI32::new(controle.GetState()?.0), niveau_modifie: AtomicBool::new(false) });
        let suivi: IAudioSessionEvents = SuiviSession { partage: partage.clone(), drapeaux: drapeaux.clone() }.into();
        controle.RegisterAudioSessionNotification(&suivi)?;
        let mut s = Self { id, qui, niveau: Niveau { volume: 1.0, muet: false }, externe: Reglage::default(), crete: 0.0, controle, volume, metre, suivi, drapeaux };
        s.relire()?;
        s.externe = Reglage::default();
        Ok(s)
    }

    /// Relit l'activité et le niveau ; faux si la session est terminée.
    fn rafraichir(&mut self) -> bool {
        match unsafe { self.controle.GetState() } {
            Ok(e) if e != AudioSessionStateExpired => { self.drapeaux.etat.store(e.0, SeqCst); self.relire().is_ok() }
            _ => false,
        }
    }

    pub fn active(&self) -> bool { self.drapeaux.etat.load(SeqCst) == AudioSessionStateActive.0 }

    fn relire(&mut self) -> Result<()> {
        let lu = unsafe { Niveau { volume: borner(self.volume.GetMasterVolume()?).unwrap_or(0.0), muet: self.volume.GetMute()?.as_bool() } };
        self.externe = Reglage::ecart(self.niveau, lu).ou(self.externe);
        self.niveau = lu;
        Ok(())
    }
    pub fn relire_si_modifie(&mut self) -> Result<()> { if self.drapeaux.niveau_modifie.swap(false, SeqCst) { self.relire() } else { Ok(()) } }

    pub fn prendre_externe(&mut self) -> Reglage { std::mem::take(&mut self.externe) }

    /// Écrit toujours, même une valeur qu'on croit déjà en place : la dernière lecture peut être
    /// périmée, un changement extérieur étant peut-être encore en route.
    pub fn regler(&mut self, r: Reglage) -> Result<()> {
        unsafe {
            for e in r.ecritures() {
                match e {
                    Ecriture::Volume(v) => { self.volume.SetMasterVolume(v, &ORIGINE)?; self.niveau.volume = v }
                    Ecriture::Muet(m) => { self.volume.SetMute(m, &ORIGINE)?; self.niveau.muet = m }
                }
            }
        }
        Ok(())
    }

    /// Aligne une session qui vient d'apparaître, donc d'être lue ; n'écrit que ce qui diffère.
    pub fn aligner(&mut self, r: Reglage) -> Result<()> {
        self.regler(Reglage { volume: r.volume.filter(|v| !proches(*v, self.niveau.volume)), muet: r.muet.filter(|m| *m != self.niveau.muet) })
    }

    pub fn lire_crete(&mut self) {
        self.crete = if self.active() { unsafe { self.metre.GetPeakValue() }.map_or(0.0, borner_crete) } else { 0.0 }
    }

    pub fn lue(&self, defaut: bool) -> SessionLue {
        let active = self.active();
        SessionLue {
            cle: self.qui.cle.clone(), nom: self.qui.nom.clone(), exe: self.qui.exe.clone(), niveau: self.niveau,
            crete: if active { self.crete } else { 0.0 }, active, defaut,
        }
    }
    pub fn crete(&self) -> f32 { self.crete }
}
impl Drop for Session {
    fn drop(&mut self) { unsafe { _ = self.controle.UnregisterAudioSessionNotification(&self.suivi) } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seul_l_arret_du_service_fait_tout_rouvrir() {
        for (raison, attendu) in [
            (DisconnectReasonServerShutdown, (true, false)), (DisconnectReasonDeviceRemoval, (false, true)),
            (DisconnectReasonFormatChanged, (false, true)), (DisconnectReasonSessionLogoff, (false, true)),
            (DisconnectReasonSessionDisconnected, (false, true)), (DisconnectReasonExclusiveModeOverride, (false, true)),
        ] {
            let mut b = Boite::default();
            signaler_deconnexion(&mut b, raison);
            assert_eq!((b.rouvrir, b.sessions), attendu, "{raison:?}");
        }
    }
}
