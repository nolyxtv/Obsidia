//! Dans son propre fichier, donc son propre processus : aucune autre session à nous sur ces sorties.
use commun::{attendre, autres_sorties, ma_cle, piste, Flux};
use obsidia_core::Commande;
use obsidia_mixer::Mixeur;
use std::time::Duration;
use windows::core::GUID;
use windows::Win32::System::Com::*;

mod commun;

/// Deux sessions de ce processus sur deux sorties : celle de la sortie par défaut fait foi.
#[test]
fn deux_sorties() {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
    let Some(ici) = Flux::essayer(0xA6) else { return };
    let Some(ailleurs) = autres_sorties().iter().find_map(|d| Flux::sur(d, 0xA7).ok()) else {
        println!("NON VÉRIFIÉ : une seule sortie utilisable");
        return;
    };
    ici.regler_dehors(0.2, false);
    ailleurs.regler_dehors(0.9, false);
    let cle = ma_cle();
    let m = Mixeur::demarrer_limite(|| {}, &cle);
    let volume = || piste(&m.etat(), &cle).map(|p| p.niveau.volume);
    attendre("piste visible", || volume().is_some());
    assert_eq!(volume(), Some(0.2));
    m.envoyer(Commande::Volume { cle: cle.clone(), volume: 0.5 });
    attendre("les deux sorties réglées", || ici.volume() == 0.5 && ailleurs.volume() == 0.5);
    std::thread::sleep(Duration::from_millis(400));
    ailleurs.regler_dehors(0.9, false);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(volume(), Some(0.5), "l'autre sortie ne compte pas");
    // Baisse extérieure sur la sortie par défaut : affichée, et la consigne est annulée.
    m.envoyer(Commande::Volume { cle: cle.clone(), volume: 0.5 });
    attendre("les deux sorties réglées à nouveau", || ailleurs.volume() == 0.5);
    std::thread::sleep(Duration::from_millis(400));
    ici.regler_dehors(0.2, false);
    attendre("baisse extérieure affichée", || volume() == Some(0.2));
    let nouvelle = Flux::ouvrir(GUID::new().unwrap().to_u128()).unwrap();
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!((ici.volume(), ailleurs.volume()), (0.2, 0.5));
    assert_eq!(nouvelle.volume(), 1.0, "consigne annulée : la nouvelle session n'est pas touchée");
}
