//! Icônes des exécutables, chargées une seule fois dans leur propre thread.
use crate::logique::{bgra_vers_rgba, premultiplie_vers_rgba};
use crate::partage::{Partage, Vivant};
use crate::Icone;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use windows::core::HSTRING;
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, IBindCtx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SHDefExtractIconW, SIIGBF_ICONONLY};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

const TAILLE: u32 = 64;

pub struct Demande { pub cle: String, pub exe: PathBuf, pub paquet: Option<String> }

/// Le thread s'arrête quand l'émetteur est détruit.
pub fn lancer(partage: &Arc<Partage>) -> Sender<Demande> {
    let (tx, rx) = channel::<Demande>();
    let (p, vivant) = (partage.clone(), Vivant::new(partage));
    // Sans thread, l'application fonctionne simplement sans icônes.
    _ = std::thread::Builder::new().name("obsidia-icones".into()).spawn(move || {
        let _vivant = vivant;
        // Le shell demande un appartement STA ; sans lui, seules les icônes du Store manqueront.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        for d in rx {
            if p.arrete() { break }
            let icone = extraire(&d.exe).or_else(|| d.paquet.as_deref().and_then(extraire_store));
            if let Some(icone) = icone { p.ranger_icone(d.cle, icone) }
        }
        if com { unsafe { CoUninitialize() } }
    });
    tx
}

struct IconeGdi(HICON);
impl Drop for IconeGdi {
    fn drop(&mut self) { unsafe { _ = DestroyIcon(self.0) } }
}
struct Image(HBITMAP);
impl Drop for Image {
    fn drop(&mut self) { if !self.0.is_invalid() { unsafe { _ = DeleteObject(self.0.into()) } } }
}
struct Contexte(HDC);
impl Drop for Contexte {
    fn drop(&mut self) { unsafe { _ = DeleteDC(self.0) } }
}

pub fn extraire(exe: &Path) -> Option<Icone> {
    unsafe {
        let mut h = HICON::default();
        // S_FALSE : le fichier n'a pas d'icône, `h` reste nul.
        let r = SHDefExtractIconW(&HSTRING::from(exe), 0, 0, Some(&mut h), None, TAILLE);
        if h.is_invalid() { return None }
        let icone = IconeGdi(h);
        if r.is_err() { return None }
        convertir(&icone)
    }
}

/// Logo d'une application du Microsoft Store.
fn extraire_store(paquet: &str) -> Option<Icone> {
    unsafe {
        let chemin = HSTRING::from(format!("shell:AppsFolder\\{paquet}"));
        let fabrique: IShellItemImageFactory = SHCreateItemFromParsingName(&chemin, None::<&IBindCtx>).ok()?;
        let cote = TAILLE as i32;
        let image = Image(fabrique.GetImage(SIZE { cx: cote, cy: cote }, SIIGBF_ICONONLY).ok()?);
        let (l, h) = dimensions(&image)?;
        let mut rgba = pixels(&contexte()?, &image, l, h)?;
        premultiplie_vers_rgba(&mut rgba);
        Some(Icone { largeur: l as u32, hauteur: h as u32, rgba })
    }
}

unsafe fn contexte() -> Option<Contexte> {
    let dc = CreateCompatibleDC(None);
    (!dc.is_invalid()).then_some(Contexte(dc))
}

unsafe fn dimensions(image: &Image) -> Option<(i32, i32)> {
    let mut b = BITMAP::default();
    if GetObjectW(image.0.into(), size_of::<BITMAP>() as i32, Some((&raw mut b).cast())) == 0 { return None }
    ((1..=256).contains(&b.bmWidth) && (1..=256).contains(&b.bmHeight)).then_some((b.bmWidth, b.bmHeight))
}

unsafe fn convertir(icone: &IconeGdi) -> Option<Icone> {
    let mut info = ICONINFO::default();
    GetIconInfo(icone.0, &mut info).ok()?;
    let (couleur, masque) = (Image(info.hbmColor), Image(info.hbmMask));
    // Icône monochrome (sans image couleur) : format d'avant Windows 95, ignoré.
    if couleur.0.is_invalid() { return None }
    let (l, h) = dimensions(&couleur)?;
    let dc = contexte()?;
    let mut rgba = pixels(&dc, &couleur, l, h)?;
    let masque = if masque.0.is_invalid() { None } else { pixels(&dc, &masque, l, h) };
    bgra_vers_rgba(&mut rgba, masque.as_deref());
    Some(Icone { largeur: l as u32, hauteur: h as u32, rgba })
}

/// Pixels BGRA, première ligne en haut.
unsafe fn pixels(dc: &Contexte, image: &Image, l: i32, h: i32) -> Option<Vec<u8>> {
    let mut entete = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: l, biHeight: -h,
            biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default()
        },
        ..Default::default()
    };
    let mut octets = vec![0u8; (l * h * 4) as usize];
    let lignes = GetDIBits(dc.0, image.0, 0, h as u32, Some(octets.as_mut_ptr().cast()), &mut entete, DIB_RGB_COLORS);
    (lignes == h).then_some(octets)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS, GR_USEROBJECTS};

    #[test]
    fn icone_reelle_sans_fuite() {
        let explorer = PathBuf::from(std::env::var("WINDIR").unwrap()).join("explorer.exe");
        let i = extraire(&explorer).unwrap();
        assert_eq!((i.largeur, i.hauteur, i.rgba.len()), (64, 64, 64 * 64 * 4));
        let px = |x: usize, y: usize| <[u8; 4]>::try_from(&i.rgba[(y * 64 + x) * 4..][..4]).unwrap();
        assert_eq!(px(0, 0)[3], 0, "coin transparent");
        // Le dossier de l'explorateur est jaune : rouge nettement au-dessus du bleu.
        let jaunes = i.rgba.chunks(4).filter(|p| p[3] > 200 && p[0] > 200 && p[0] > p[2].saturating_add(60)).count();
        assert!(jaunes > 300, "{jaunes} pixels jaunes");

        let objets = || unsafe { (GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS), GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS)) };
        let avant = objets();
        for _ in 0..100 { extraire(&explorer); }
        let apres = objets();
        println!("objets GDI/USER : {avant:?} -> {apres:?}");
        assert!(apres.0 <= avant.0 + 5 && apres.1 <= avant.1 + 5);
        assert!(extraire(Path::new("D:\\inexistant.exe")).is_none());
    }
}
