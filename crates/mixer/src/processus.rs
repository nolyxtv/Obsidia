//! Identité de l'application derrière une session.
use crate::logique::{fichier_depuis_identifiant, nom_lisible};
use obsidia_core::CLE_SYSTEME;
use std::collections::HashMap;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use windows::core::{w, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Threading::*;

#[derive(Clone, Debug)]
pub struct Identite {
    pub cle: String,
    pub nom: String,
    pub exe: Option<PathBuf>,
    /// Identifiant d'application du Microsoft Store, dont l'icône n'est souvent pas dans l'exécutable.
    pub paquet: Option<String>,
}

/// Noms déjà lus, par exécutable : la lecture touche le disque.
#[derive(Default)]
pub struct Noms(HashMap<PathBuf, String>);

impl Noms {
    /// Du plus précis au plus général : chemin du processus, liste des processus (accessible même
    /// pour un processus protégé), identifiant de session, puis simple numéro.
    pub fn identifier(&mut self, pid: u32, id_session: &str, systeme: bool) -> Identite {
        if systeme { return Identite { cle: CLE_SYSTEME.into(), nom: "Sons système".into(), exe: None, paquet: None } }
        if let Some((exe, paquet)) = executable(pid) {
            if let Some(fichier) = exe.file_name().map(|f| f.to_string_lossy().into_owned()) {
                let nom = self.0.entry(exe.clone()).or_insert_with(|| nom_lisible(description(&exe).as_deref(), &fichier)).clone();
                return Identite { cle: fichier.to_lowercase(), nom, exe: Some(exe), paquet };
            }
        }
        match nom_dans_la_liste(pid).or_else(|| fichier_depuis_identifiant(id_session).map(str::to_owned)) {
            Some(f) => Identite { cle: f.to_lowercase(), nom: nom_lisible(None, &f), exe: None, paquet: None },
            None => Identite { cle: format!("#pid{pid}"), nom: format!("Processus {pid}"), exe: None, paquet: None },
        }
    }
}

struct Poignee(HANDLE);
impl Drop for Poignee {
    fn drop(&mut self) { unsafe { _ = CloseHandle(self.0) } }
}

fn executable(pid: u32) -> Option<(PathBuf, Option<String>)> {
    if pid == 0 { return None }
    unsafe {
        let p = Poignee(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut tampon = vec![0u16; 32768];
        let mut n = tampon.len() as u32;
        QueryFullProcessImageNameW(p.0, PROCESS_NAME_WIN32, PWSTR(tampon.as_mut_ptr()), &mut n).ok()?;
        if n == 0 { return None }
        let exe = OsString::from_wide(&tampon[..n as usize]).into();
        // La longueur renvoyée compte le zéro final.
        let mut n = tampon.len() as u32;
        let paquet = GetApplicationUserModelId(p.0, &mut n, Some(PWSTR(tampon.as_mut_ptr())))
            .is_ok().then(|| String::from_utf16_lossy(&tampon[..(n as usize).saturating_sub(1)]));
        Some((exe, paquet))
    }
}

fn nom_dans_la_liste(pid: u32) -> Option<String> {
    if pid == 0 { return None }
    unsafe {
        let liste = Poignee(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?);
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut suite = Process32FirstW(liste.0, &mut e);
        while suite.is_ok() {
            if e.th32ProcessID == pid {
                let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                return (n > 0).then(|| String::from_utf16_lossy(&e.szExeFile[..n]));
            }
            suite = Process32NextW(liste.0, &mut e);
        }
        None
    }
}

/// FileDescription de l'exécutable, dans la langue que déclare le fichier.
fn description(exe: &Path) -> Option<String> {
    let chemin = HSTRING::from(exe);
    unsafe {
        let taille = GetFileVersionInfoSizeW(&chemin, None);
        if taille == 0 { return None }
        // u32 pour l'alignement des structures renvoyées.
        let mut bloc = vec![0u32; (taille as usize).div_ceil(4)];
        GetFileVersionInfoW(&chemin, None, taille, bloc.as_mut_ptr().cast()).ok()?;
        let lire = |cle: PCWSTR| {
            let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
            (VerQueryValueW(bloc.as_ptr().cast(), cle, &mut p, &mut n).as_bool() && !p.is_null() && n > 0).then_some((p.cast_const(), n as usize))
        };
        // Longueur en octets pour les traductions, en caractères pour les textes.
        let mut langues: Vec<(u16, u16)> = lire(w!("\\VarFileInfo\\Translation"))
            .map(|(p, n)| std::slice::from_raw_parts(p.cast::<[u16; 2]>(), n / 4).iter().map(|l| (l[0], l[1])).collect())
            .unwrap_or_default();
        langues.extend([(0x0409, 0x04B0), (0x0409, 0x04E4), (0, 0x04B0)]);
        langues.into_iter().find_map(|(langue, page)| {
            let (p, n) = lire(PCWSTR(HSTRING::from(format!("\\StringFileInfo\\{langue:04x}{page:04x}\\FileDescription")).as_ptr()))?;
            let texte = String::from_utf16_lossy(std::slice::from_raw_parts(p.cast::<u16>(), n));
            let texte = texte.split('\0').next()?.trim();
            (!texte.is_empty()).then(|| texte.to_owned())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processus_reels() {
        let mut noms = Noms::default();
        let moi = noms.identifier(std::process::id(), "", false);
        assert_eq!(moi.exe, std::env::current_exe().ok());
        assert_eq!(moi.cle, moi.exe.unwrap().file_name().unwrap().to_string_lossy().to_lowercase());
        // « System » (pid 4) est protégé : repli sans erreur.
        let systeme = noms.identifier(4, "", false);
        assert_eq!((systeme.cle.as_str(), systeme.exe), ("system", None));
        // Processus disparu : identifiant de session, puis numéro.
        assert_eq!(noms.identifier(u32::MAX, r"{x}|\Device\V3\Jeu.exe%b{0}", false).cle, "jeu.exe");
        assert_eq!(noms.identifier(u32::MAX, "", false).nom, format!("Processus {}", u32::MAX));
        assert_eq!(noms.identifier(0, "", true).cle, CLE_SYSTEME);
    }

    #[test]
    fn description_reelle() {
        let explorer = PathBuf::from(std::env::var("WINDIR").unwrap()).join("explorer.exe");
        let d = description(&explorer).unwrap();
        println!("explorer.exe : {d}");
        assert!(d.contains("Windows"));
        assert_eq!(description(Path::new("D:\\inexistant.exe")), None);
    }
}
