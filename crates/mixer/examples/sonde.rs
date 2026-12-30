//! Affiche ce que voit le moteur, en LECTURE SEULE (aucune commande n'est envoyée).
//! `cargo run -p obsidia-mixer --example sonde -- [secondes] [planche.bmp]`
//! Le second argument, facultatif, enregistre les icônes sur fond gris.
use obsidia_core::Niveau;
use obsidia_mixer::{Icone, Mixeur};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

fn cpu() -> Duration {
    let mut t = [FILETIME::default(); 4];
    let [a, b, noyau, util] = &mut t;
    unsafe { GetProcessTimes(GetCurrentProcess(), a, b, noyau, util).expect("GetProcessTimes") };
    let n = |f: &FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
    Duration::from_nanos((n(&t[2]) + n(&t[3])) * 100)
}

fn texte(n: Niveau) -> String { format!("{:>3.0} %{}", n.volume * 100.0, if n.muet { " muet" } else { "" }) }

fn main() {
    let mut args = std::env::args().skip(1);
    let secondes: u64 = args.next().and_then(|a| a.parse().ok()).unwrap_or(10);
    let planche = args.next();
    let reveils = Arc::new(AtomicU32::new(0));
    let t = Instant::now();
    let m = Mixeur::demarrer_limite({ let r = reveils.clone(); move || { r.fetch_add(1, Ordering::Relaxed); } }, "");
    while m.etat() == Default::default() && t.elapsed() < Duration::from_secs(5) { std::thread::sleep(Duration::from_millis(1)) }
    println!("premier état en {:?}", t.elapsed());
    std::thread::sleep(Duration::from_secs(1));
    let (cpu0, t0, r0) = (cpu(), Instant::now(), reveils.load(Ordering::Relaxed));
    for _ in 0..secondes.div_ceil(5) {
        std::thread::sleep(Duration::from_secs(5).min(Duration::from_secs(secondes).saturating_sub(t0.elapsed())));
        let e = m.etat();
        println!("--- {:.1} s, {} réveils", t0.elapsed().as_secs_f32(), reveils.load(Ordering::Relaxed) - r0);
        if let Some(x) = &e.erreur { println!("erreur : {x}") }
        if let Some(g) = &e.general { println!("[général] {} : {}, crête {:.3}", g.peripherique, texte(g.niveau), g.crete) }
        for p in &e.pistes { println!("{:<28} {:<24} {}, crête {:.3}{}", p.nom, p.cle, texte(p.niveau), p.crete, if p.active { ", active" } else { "" }) }
    }
    let (duree, c, r) = (t0.elapsed(), cpu() - cpu0, reveils.load(Ordering::Relaxed) - r0);
    println!("CPU : {c:?} en {duree:?}, soit {:.3} % d'un cœur ; {:.1} réveils/s", 100.0 * c.as_secs_f64() / duree.as_secs_f64(), r as f64 / duree.as_secs_f64());
    let icones: Vec<Icone> = m.etat().pistes.iter().filter_map(|p| {
        let i = m.icone(&p.cle);
        match &i {
            Some(i) => println!("icône {} : {}x{}, {} pixels opaques", p.cle, i.largeur, i.hauteur, i.rgba.chunks(4).filter(|p| p[3] == 255).count()),
            None => println!("icône {} : aucune", p.cle),
        }
        i
    }).collect();
    if let Some(f) = planche.filter(|_| !icones.is_empty()) { std::fs::write(&f, bmp(&icones)).expect("planche"); println!("planche : {f}") }
    let t = Instant::now();
    drop(m);
    println!("arrêt en {:?}", t.elapsed());
}

/// Icônes côte à côte sur fond gris, en BMP 32 bits.
fn bmp(icones: &[Icone]) -> Vec<u8> {
    let (l, h) = (icones.iter().map(|i| i.largeur).sum::<u32>(), icones.iter().map(|i| i.hauteur).max().unwrap_or(0));
    let mut px = vec![128u8; (l * h * 4) as usize];
    let mut x0 = 0;
    for i in icones {
        for (n, p) in i.rgba.chunks(4).enumerate() {
            let o = ((n as u32 / i.largeur * l + x0 + n as u32 % i.largeur) * 4) as usize;
            for c in 0..3 { px[o + c] = ((p[2 - c] as u32 * p[3] as u32 + 128 * (255 - p[3] as u32)) / 255) as u8 }
        }
        x0 += i.largeur;
    }
    let mut f = b"BM".to_vec();
    for v in [54 + px.len() as u32, 0, 54, 40, l, (h as i32).wrapping_neg() as u32, 1 | 32 << 16, 0, px.len() as u32, 0, 0, 0, 0] { f.extend(v.to_le_bytes()) }
    f.extend(px);
    f
}
