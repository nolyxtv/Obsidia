//! Essai réel sur la session de ce processus de test uniquement : flux silencieux, volume non
//! mémorisé par Windows (NOPERSIST). Ni le volume général ni les autres applications ne sont touchés.
use obsidia_core::{Commande, Etat, Piste};
use obsidia_mixer::Mixeur;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{Result, GUID};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

struct Flux { client: IAudioClient, volume: ISimpleAudioVolume }

impl Flux {
    fn ouvrir(session: u128) -> Result<Self> {
        unsafe {
            let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let client: IAudioClient = e.GetDefaultAudioEndpoint(eRender, eConsole)?.Activate(CLSCTX_ALL, None)?;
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
    fn volume(&self) -> f32 { unsafe { self.volume.GetMasterVolume().unwrap() } }
    fn muet(&self) -> bool { unsafe { self.volume.GetMute().unwrap().as_bool() } }
}
impl Drop for Flux {
    fn drop(&mut self) { unsafe { _ = self.client.Stop() } }
}

fn attendre(quoi: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(8), "délai dépassé : {quoi}");
        std::thread::sleep(Duration::from_millis(2));
    }
    println!("{quoi} : {:?}", t.elapsed());
}

fn piste(e: &Etat, cle: &str) -> Option<Piste> { e.pistes.iter().find(|p| p.cle == cle).cloned() }

#[test]
fn volume_et_sourdine_de_notre_session() {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
    let a = match Flux::ouvrir(0xA1) {
        Ok(f) => f,
        Err(e) => { println!("NON VÉRIFIÉ : pas de sortie audio utilisable ({e})"); return }
    };
    let cle = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().to_lowercase();
    let reveils = Arc::new(AtomicU32::new(0));
    let m = Mixeur::demarrer({ let r = reveils.clone(); move || { r.fetch_add(1, Ordering::SeqCst); } });
    let vue = || piste(&m.etat(), &cle);
    let volume = |v: f32| m.envoyer(Commande::Volume { cle: cle.clone(), volume: v });

    attendre("session visible et active", || vue().is_some_and(|p| p.active));
    let autres = |e: Etat| (e.general.map(|g| g.niveau), e.pistes.into_iter().filter(|p| p.cle != cle).map(|p| (p.cle, p.niveau)).collect::<Vec<_>>());
    let avant = autres(m.etat());

    // Rafale : l'état suit chaque valeur sans jamais revenir en arrière.
    for i in (37..=100).rev() {
        let v = i as f32 / 100.0;
        volume(v);
        for _ in 0..5 {
            assert_eq!(vue().unwrap().niveau.volume, v);
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    attendre("volume appliqué", || (a.volume() - 0.37).abs() < 1e-4);
    m.envoyer(Commande::Muet { cle: cle.clone(), muet: true });
    assert!(vue().unwrap().niveau.muet);
    attendre("sourdine appliquée", || a.muet());
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(700) {
        let n = vue().unwrap().niveau;
        assert!(n.volume == 0.37 && n.muet, "saut : {n:?}");
        std::thread::sleep(Duration::from_millis(2));
    }

    // Valeurs refusées ou bornées.
    volume(f32::NAN);
    m.envoyer(Commande::Volume { cle: "inconnue.exe".into(), volume: 0.0 });
    std::thread::sleep(Duration::from_millis(100));
    assert!((a.volume() - 0.37).abs() < 1e-4);
    volume(-5.0);
    attendre("borne basse", || a.volume() == 0.0);
    volume(f32::INFINITY);
    attendre("borne haute", || a.volume() == 1.0);
    volume(0.37);
    attendre("retour à 37 %", || (a.volume() - 0.37).abs() < 1e-4);

    // L'application ouvre une autre session à 100 % : alignée, sans que le curseur bouge.
    let b = Flux::ouvrir(0xB2).unwrap();
    assert_eq!(b.volume(), 1.0);
    attendre("seconde session alignée", || {
        assert_eq!(vue().unwrap().niveau.volume, 0.37);
        (b.volume() - 0.37).abs() < 1e-4 && b.muet()
    });

    // Changement extérieur (sans notre signature) : il est reflété et n'est pas combattu.
    std::thread::sleep(Duration::from_millis(300));
    unsafe {
        b.volume.SetMasterVolume(0.8, std::ptr::null()).unwrap();
        b.volume.SetMute(false, std::ptr::null()).unwrap();
    }
    attendre("changement extérieur reflété", || vue().unwrap().niveau == obsidia_core::Niveau { volume: 0.8, muet: false });
    std::thread::sleep(Duration::from_millis(700));
    assert!((b.volume() - 0.8).abs() < 1e-4 && (a.volume() - 0.37).abs() < 1e-4);
    volume(0.5);
    m.envoyer(Commande::Muet { cle: cle.clone(), muet: false });
    attendre("groupe entier réglé", || [&a, &b].iter().all(|f| (f.volume() - 0.5).abs() < 1e-4 && !f.muet()));

    // Fermeture puis réouverture : la piste ne disparaît pas et retrouve son réglage.
    drop((a, b));
    std::thread::sleep(Duration::from_millis(500));
    assert!(vue().is_some_and(|p| p.niveau.volume == 0.5 && !p.active));
    let c = Flux::ouvrir(0xA1).unwrap();
    attendre("session rouverte alignée", || {
        assert_eq!(vue().unwrap().niveau.volume, 0.5);
        (c.volume() - 0.5).abs() < 1e-4 && vue().unwrap().active
    });

    let apres = autres(m.etat());
    // Seulement signalé : l'utilisateur peut régler son volume pendant l'essai.
    println!("reste de la machine inchangé : {}", avant == apres);
    println!("icône du processus de test : {:?}", m.icone(&cle).map(|i| i.largeur));

    drop(c);
    let t = Instant::now();
    drop(m);
    println!("arrêt : {:?}", t.elapsed());
    assert!(t.elapsed() < Duration::from_millis(500));
    let n = reveils.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(n, reveils.load(Ordering::SeqCst), "réveil après l'arrêt");
}

/// Rôle joué par le processus enfant de l'essai suivant : ouvre un flux, le ferme au premier
/// message, se termine au second.
#[test]
#[ignore = "lancé par une_application_se_ferme"]
fn enfant() {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
    let f = Flux::ouvrir(0xC3).unwrap();
    let mut s = String::new();
    std::io::stdin().read_line(&mut s).unwrap();
    drop(f);
    std::io::stdin().read_line(&mut s).unwrap();
}

#[test]
fn une_application_se_ferme() {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
    if Flux::ouvrir(0xD4).is_err() { println!("NON VÉRIFIÉ : pas de sortie audio utilisable"); return }
    let exe = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("Obsidia-Essai.exe");
    std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
    let m = Mixeur::demarrer(|| {});
    let vue = || piste(&m.etat(), "obsidia-essai.exe");
    let mut enfant = Command::new(&exe).args(["--ignored", "--exact", "enfant"]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    let mut ordre = enfant.stdin.take().unwrap();
    attendre("application apparue", || vue().is_some_and(|p| p.active));
    assert_eq!(vue().unwrap().nom, "Obsidia-Essai");
    assert_eq!(vue().unwrap().exe.as_deref(), Some(exe.as_path()));
    writeln!(ordre).unwrap();
    attendre("flux fermé", || vue().is_none_or(|p| !p.active));
    std::thread::sleep(Duration::from_secs(3));
    println!("piste présente 3 s après la fermeture du flux, processus vivant : {}", vue().is_some());
    writeln!(ordre).unwrap();
    enfant.wait().unwrap();
    attendre("piste retirée après la fin du processus", || vue().is_none());
}
