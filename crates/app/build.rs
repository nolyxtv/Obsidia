//! Dessine l'icône (l'éclat de l'interface) et l'embarque dans l'exécutable.
#[allow(dead_code)]
#[path = "src/geometrie.rs"]
mod geometrie;

use geometrie::{braise, contient, ecartee, verre, FACETTES, P};
use std::{env, fs, path::PathBuf};

fn icone(taille: u32) -> Vec<u8> {
    // Aux petites tailles, les fentes doivent rester visibles.
    let ecart = if taille <= 24 { 0.16 } else if taille <= 48 { 0.12 } else { 0.085 };
    let facettes: Vec<Vec<P>> = (0..FACETTES.len()).map(|i| ecartee(i, ecart)).collect();
    let coeur: Vec<P> =
        geometrie::POINTS[..geometrie::CONTOUR].iter().map(|p| [p[0] * 1.02, p[1] * 1.02]).collect();
    const SOUS: u32 = 5;
    let mut rgba = Vec::with_capacity((taille * taille * 4) as usize);
    for y in 0..taille {
        for x in 0..taille {
            let (mut somme, mut couverts) = ([0.0f32; 3], 0u32);
            for sy in 0..SOUS {
                for sx in 0..SOUS {
                    let n = |v: u32, s: u32| {
                        ((v as f32 + (s as f32 + 0.5) / SOUS as f32) / taille as f32 * 2.0 - 1.0) * 1.16
                    };
                    let p = [n(x, sx), n(y, sy)];
                    let couleur = if let Some(i) = facettes.iter().position(|f| contient(f, p)) {
                        Some(verre(&FACETTES[i], p))
                    } else if contient(&coeur, p) {
                        let d = (p[0] * p[0] * 2.0 + p[1] * p[1]).sqrt();
                        Some(braise(1.0 - d))
                    } else {
                        None
                    };
                    if let Some(c) = couleur {
                        couverts += 1;
                        (0..3).for_each(|k| somme[k] += c[k]);
                    }
                }
            }
            let n = couverts.max(1) as f32;
            rgba.extend(somme.map(|v| (v / n).round() as u8));
            rgba.push((couverts * 255 / (SOUS * SOUS)) as u8);
        }
    }
    rgba
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/geometrie.rs");
    let sortie = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));

    let mut dossier = ico::IconDir::new(ico::ResourceType::Icon);
    for taille in [16, 20, 24, 32, 40, 48, 64, 128, 256] {
        let image = ico::IconImage::from_rgba_data(taille, taille, icone(taille));
        let entree = if taille == 256 {
            ico::IconDirEntry::encode_as_png(&image)
        } else {
            ico::IconDirEntry::encode_as_bmp(&image)
        };
        dossier.add_entry(entree.expect("icône"));
    }
    let chemin = sortie.join("obsidia.ico");
    dossier.write(fs::File::create(&chemin).expect("obsidia.ico")).expect("obsidia.ico");
    fs::write(sortie.join("icone_64.rgba"), icone(64)).expect("icone_64.rgba");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon(chemin.to_str().expect("chemin de l'icône"))
            .set_language(0x040C)
            .set("ProductName", "Obsidia")
            .set("FileDescription", "Obsidia")
            .set("InternalName", "Obsidia")
            .set("OriginalFilename", "Obsidia.exe")
            .set("LegalCopyright", "Obsidia")
            .compile()
            .expect("ressource Windows");
    }
}
