//! Essai réel sur la session de ce processus de test uniquement : flux silencieux, volume non
//! mémorisé par Windows (NOPERSIST). Ni le volume général ni les autres applications ne sont touchés.
use obsidia_core::{Commande, Etat};
use obsidia_mixer::Mixeur;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use commun::{attendre, ma_cle, piste, Flux};
use windows::core::{implement, Interface, Result, BOOL, GUID, PCWSTR};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

mod commun;

/// Les essais qui partagent la session de ce processus passent un par un.
fn seul() -> std::sync::MutexGuard<'static, ()> {
    static V: std::sync::Mutex<()> = std::sync::Mutex::new(());
    V.lock().unwrap_or_else(|e| e.into_inner())
}

#[test]
fn volume_et_sourdine_de_notre_session() {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
    let _seul = seul();
    let Some(a) = Flux::essayer(0xA1) else { return };
    let cle = ma_cle();
    let reveils = Arc::new(AtomicU32::new(0));
    let m = Mixeur::demarrer_limite({ let r = reveils.clone(); move || { r.fetch_add(1, Ordering::SeqCst); } }, &cle);
    let vue = || piste(&m.etat(), &cle);
    let volume = |v: f32| m.envoyer(Commande::Volume { cle: cle.clone(), volume: v });

    attendre("session visible et active", || vue().is_some_and(|p| p.active));
    let autres = |e: Etat| (e.general.map(|g| g.niveau), e.pistes.into_iter().filter(|p| p.cle != cle && !p.cle.starts_with("obsidia-")).map(|p| (p.cle, p.niveau)).collect::<Vec<_>>());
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
    b.regler_dehors(0.8, false);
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
    if avant != apres { println!("  avant {avant:?}\n  après {apres:?}") }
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
    if let Ok(v) = std::env::var("OBSIDIA_ESSAI_VOLUME") {
        // Après la découverte de la session par le moteur.
        std::thread::sleep(Duration::from_millis(400));
        f.regler_dehors(v.parse().unwrap(), false);
    }
    let mut s = String::new();
    std::io::stdin().read_line(&mut s).unwrap();
    drop(f);
    std::io::stdin().read_line(&mut s).unwrap();
}

#[test]
fn une_application_se_ferme() {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
    if Flux::essayer(0xD4).is_none() { return }
    let exe = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("Obsidia-Essai.exe");
    std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
    let m = Mixeur::demarrer_limite(|| {}, "obsidia-essai.exe");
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

/// Application relancée sans aucune commande d'Obsidia : elle retrouve son niveau, et un
/// changement fait ensuite hors d'Obsidia est respecté.
#[test]
fn application_relancee_sans_consigne() {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
    if Flux::essayer(0xD5).is_none() { return }
    let exe = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("Obsidia-Relance.exe");
    std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
    let m = Mixeur::demarrer_limite(|| {}, "obsidia-relance.exe");
    let vue = || piste(&m.etat(), "obsidia-relance.exe");
    let lancer = |volume: Option<&str>| {
        let mut c = Command::new(&exe);
        c.args(["--ignored", "--exact", "enfant"]).stdin(Stdio::piped()).stdout(Stdio::null());
        if let Some(v) = volume { c.env("OBSIDIA_ESSAI_VOLUME", v); }
        c.spawn().unwrap()
    };
    let finir = |mut e: std::process::Child| { e.stdin.take().unwrap().write_all(b"\n\n").unwrap(); e.wait().unwrap(); };

    let premier = lancer(Some("0.5"));
    attendre("application à 50 %", || vue().is_some_and(|p| p.niveau.volume == 0.5));
    finir(premier);
    // Entre la disparition de la piste (2 s) et la fin du délai des profils (4 s).
    std::thread::sleep(Duration::from_millis(3300));
    assert!(vue().is_none());
    let second = lancer(None);
    attendre("application relancée", || vue().is_some());
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(1) {
        assert_eq!(vue().unwrap().niveau.volume, 0.5);
        std::thread::sleep(Duration::from_millis(5));
    }
    finir(second);
    // Relancée avec un réglage à elle, fait après l'ouverture : il est gardé.
    std::thread::sleep(Duration::from_millis(500));
    let troisieme = lancer(Some("0.8"));
    attendre("réglage de l'application gardé", || vue().is_some_and(|p| p.niveau.volume == 0.8));
    std::thread::sleep(Duration::from_millis(1200));
    assert_eq!(vue().unwrap().niveau.volume, 0.8);
    finir(troisieme);
}

#[implement(IAudioSessionEvents)]
struct Journal(Arc<std::sync::Mutex<Vec<(f32, bool)>>>);
impl IAudioSessionEvents_Impl for Journal_Impl {
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> { Ok(()) }
    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> { Ok(()) }
    fn OnSimpleVolumeChanged(&self, v: f32, m: BOOL, _: *const GUID) -> Result<()> { self.0.lock().unwrap().push((v, m.as_bool())); Ok(()) }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> { Ok(()) }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> { Ok(()) }
    fn OnStateChanged(&self, _: AudioSessionState) -> Result<()> { Ok(()) }
    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> { Ok(()) }
}

/// Profil « muet, 100 % » sur une piste à 10 % : jamais 100 % audible, à l'aller comme au retour.
#[test]
fn jamais_plus_fort_en_passant() {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
    let _seul = seul();
    let Some(f) = Flux::essayer(0xA8) else { return };
    let cle = ma_cle();
    let m = Mixeur::demarrer_limite(|| {}, &cle);
    attendre("piste visible", || piste(&m.etat(), &cle).is_some());
    let journal = Arc::new(std::sync::Mutex::new(Vec::new()));
    let controle: IAudioSessionControl = f.volume.cast().unwrap();
    let suivi: IAudioSessionEvents = Journal(journal.clone()).into();
    unsafe { controle.RegisterAudioSessionNotification(&suivi).unwrap() };
    for _ in 0..5 {
        for (muet, volume) in [(false, 0.1), (true, 1.0)] {
            let (a, b) = (Commande::Muet { cle: cle.clone(), muet }, Commande::Volume { cle: cle.clone(), volume });
            // Même ordre d'envoi que les profils.
            for c in if muet { [a, b] } else { [b, a] } { m.envoyer(c) }
            attendre("réglage appliqué", || f.volume() == volume && f.muet() == muet);
        }
    }
    std::thread::sleep(Duration::from_millis(100));
    unsafe { controle.UnregisterAudioSessionNotification(&suivi).unwrap() };
    let vus = journal.lock().unwrap().clone();
    println!("{vus:?}");
    // Le tout premier passage part de la session neuve, à 100 % et audible.
    let debut = vus.iter().position(|v| *v == (0.1, false)).unwrap();
    assert!(vus[debut..].iter().all(|(v, muet)| *muet || *v <= 0.1 + 1e-6), "100 % audible en passant");
}
