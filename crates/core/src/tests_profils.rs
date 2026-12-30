use super::*;

fn piste(cle: &str, volume: f32, muet: bool) -> Piste {
    Piste { cle: cle.into(), nom: cle.into(), exe: None, niveau: Niveau { volume, muet }, crete: 0.0, active: true }
}
fn etat(pistes: &[(&str, f32)]) -> Etat {
    let general = crate::General {
        peripherique: "Casque".into(), niveau: Niveau { volume: 0.8, muet: false }, crete: 0.0,
    };
    Etat { general: Some(general), pistes: pistes.iter().map(|(c, v)| piste(c, *v, false)).collect(), erreur: None }
}
fn erreur(pistes: &[(&str, f32)]) -> Etat { Etat { erreur: Some("panne".into()), ..etat(pistes) } }
fn volume(cle: &str, volume: f32) -> Commande { Commande::Volume { cle: cle.into(), volume } }
fn muet(cle: &str, muet: bool) -> Commande { Commande::Muet { cle: cle.into(), muet } }
fn noms(p: &Profils) -> Vec<&str> { p.liste().iter().map(|p| p.nom.as_str()).collect() }
fn trois() -> Profils {
    let mut p = Profils::default();
    for nom in ["A", "B", "C"] { p.creer(nom, &etat(&[("a.exe", 0.5)])).unwrap(); }
    p
}

// --- Gestion de la liste

#[test]
fn creer_enregistre_les_pistes_et_active() {
    let mut p = Profils::default();
    let mut e = etat(&[("a.exe", 0.5), ("nan.exe", f32::NAN), ("fort.exe", 1.5)]);
    e.pistes.push(piste("b.exe", 0.2, true));
    assert_eq!(p.creer("  Jeu \n", &e), Ok(0));
    assert_eq!(p.actif(), Some(0));
    assert_eq!(noms(&p), ["Jeu"]);
    let n = &p.liste()[0].niveaux;
    assert_eq!(n.len(), 3);
    assert_eq!(n["b.exe"], Niveau { volume: 0.2, muet: true });
    assert_eq!(n["fort.exe"].volume, 1.0);
    assert_eq!(p.creer("Film", &e), Ok(1));
    assert_eq!(p.actif(), Some(1));
}

#[test]
fn noms_refuses() {
    let mut p = Profils::default();
    p.creer("Été", &etat(&[])).unwrap();
    for nom in ["", "   ", "\t\n", "été", " ÉTÉ ", &"é".repeat(41)] {
        assert!(p.creer(nom, &etat(&[])).is_err(), "{nom:?}");
    }
    assert_eq!(p.liste().len(), 1);
    assert_eq!(p.creer(&"é".repeat(40), &etat(&[])), Ok(1));
}

#[test]
fn creer_et_mettre_a_jour_refusent_un_etat_illisible() {
    let mut p = trois();
    assert!(p.creer("D", &erreur(&[])).is_err());
    assert!(p.mettre_a_jour(0, &erreur(&[])).is_err());
    assert_eq!(p, trois());
}

#[test]
fn renommer() {
    let mut p = trois();
    p.renommer(0, " a ").unwrap();
    assert_eq!(noms(&p), ["a", "B", "C"]);
    assert!(p.renommer(0, "b").is_err());
    assert!(p.renommer(0, " ").is_err());
    assert_eq!(noms(&p), ["a", "B", "C"]);
}

#[test]
fn mettre_a_jour_garde_les_absentes() {
    let mut p = Profils::default();
    p.creer("A", &etat(&[("a.exe", 0.5), ("b.exe", 0.5)])).unwrap();
    p.mettre_a_jour(0, &etat(&[("b.exe", 0.9), ("c.exe", 0.1)])).unwrap();
    let v: Vec<_> = p.liste()[0].niveaux.iter().map(|(c, n)| (c.as_str(), n.volume)).collect();
    assert_eq!(v, [("a.exe", 0.5), ("b.exe", 0.9), ("c.exe", 0.1)]);
}

#[test]
fn supprimer_garde_actif_coherent() {
    for (actif, supprime, attendu) in
        [(2, 0, Some(1)), (0, 2, Some(0)), (1, 1, None), (2, 2, None), (1, 9, Some(1))]
    {
        let mut p = trois();
        p.activer(actif, &etat(&[]));
        p.supprimer(supprime);
        assert_eq!(p.actif(), attendu, "actif {actif}, supprimé {supprime}");
    }
}

#[test]
fn indices_invalides_sans_effet() {
    let mut p = trois();
    let e = etat(&[("a.exe", 0.1)]);
    for i in [3, usize::MAX] {
        assert!(p.mettre_a_jour(i, &e).is_err());
        assert!(p.renommer(i, "Z").is_err());
        assert!(p.activer(i, &e).is_empty());
        p.supprimer(i);
    }
    assert_eq!(p, trois());
    let mut vide = Profils::default();
    vide.supprimer(0);
    assert!(vide.activer(0, &e).is_empty() && vide.suivre(&e).is_empty() && !vide.modifie(&e));
    assert_eq!(vide.actif(), None);
}

// --- Activation

#[test]
fn activer_ne_rend_que_l_utile() {
    let mut p = Profils::default();
    let mut e = etat(&[("a.exe", 0.5), ("b.exe", 0.5), ("absente.exe", 0.5)]);
    e.pistes.push(piste("m.exe", 0.3, true));
    e.pistes.push(piste("n.exe", 0.3, false));
    p.creer("A", &e).unwrap();
    p.desactiver();
    assert_eq!(p.actif(), None);

    let mut e = etat(&[("a.exe", 0.504), ("b.exe", 0.51), ("hors.exe", 0.1)]);
    e.pistes.push(piste("m.exe", 0.9, false));
    e.pistes.push(piste("n.exe", 0.9, true));
    e.general = Some(crate::General {
        peripherique: "Casque".into(), niveau: Niveau { volume: 0.1, muet: true }, crete: 0.0,
    });
    assert!(!p.modifie(&e));
    // Sourdine mise avant le volume, retirée après.
    assert_eq!(p.activer(0, &e), [
        volume("b.exe", 0.5), muet("m.exe", true), volume("m.exe", 0.3), volume("n.exe", 0.3), muet("n.exe", false),
    ]);
    assert_eq!(p.actif(), Some(0));
}

#[test]
fn modifie_suit_les_memes_tolerances() {
    let mut p = Profils::default();
    p.creer("A", &etat(&[("a.exe", 0.5)])).unwrap();
    assert!(!p.modifie(&etat(&[("a.exe", 0.504)])));
    assert!(p.modifie(&etat(&[("a.exe", 0.51)])));
    assert!(p.modifie(&Etat { pistes: vec![piste("a.exe", 0.5, true)], ..Etat::default() }));
    assert!(!p.modifie(&etat(&[("autre.exe", 0.1)])));
    assert!(!p.modifie(&etat(&[])));
    p.desactiver();
    assert!(!p.modifie(&etat(&[("a.exe", 0.1)])));
}

// --- Suivi

/// Profil « a.exe et b.exe à 50 % », avec une horloge simulée en millisecondes.
struct Banc { p: Profils, zero: Instant }
impl Banc {
    /// Profil activé alors que seul x.exe est présent.
    fn actif() -> Self {
        let mut b = Self::recharge();
        b.p.activer(0, &etat(&[("x.exe", 1.0)]));
        b
    }
    /// Comme au démarrage de l'application : profil actif, suivi vierge.
    fn recharge() -> Self {
        let niveaux = ["a.exe", "b.exe"].map(|c| (c.to_owned(), Niveau { volume: 0.5, muet: false })).into();
        let liste = vec![Profil { nom: "A".into(), niveaux }];
        Self { p: Profils { liste, actif: Some(0), ..Profils::default() }, zero: Instant::now() }
    }
    fn a(&mut self, ms: u64, e: &Etat) -> Vec<Commande> {
        self.p.suivre_a(e, self.zero + Duration::from_millis(ms))
    }
}

#[test]
fn suivre_regle_une_seule_fois() {
    let mut b = Banc::actif();
    let avec_a = etat(&[("x.exe", 1.0), ("a.exe", 1.0)]);
    assert_eq!(b.a(0, &avec_a), [volume("a.exe", 0.5)]);
    // Même si l'état suivant n'a pas encore pris la commande en compte, ou si l'utilisateur règle.
    assert!(b.a(30, &avec_a).is_empty());
    assert!(b.a(60_000, &etat(&[("x.exe", 1.0), ("a.exe", 0.9)])).is_empty());
}

#[test]
fn suivre_regle_a_nouveau_apres_un_vrai_depart() {
    let mut b = Banc::actif();
    let avec_a = etat(&[("x.exe", 1.0), ("a.exe", 0.9)]);
    b.a(0, &avec_a);
    assert!(b.a(100, &etat(&[("x.exe", 1.0)])).is_empty());
    assert_eq!(b.a(2_100, &avec_a), [volume("a.exe", 0.5)]);
    // Départ de toutes les applications.
    assert!(b.a(3_000, &etat(&[])).is_empty());
    assert_eq!(b.a(9_000, &avec_a), [volume("a.exe", 0.5)]);
}

#[test]
fn suivre_ignore_une_absence_breve() {
    let mut b = Banc::actif();
    let manuel = etat(&[("a.exe", 0.9), ("b.exe", 0.9)]);
    b.a(0, &manuel);
    assert!(b.a(100, &etat(&[])).is_empty());
    assert!(b.a(200, &etat(&[("a.exe", 0.9)])).is_empty());
    assert!(b.a(300, &manuel).is_empty());
    // Les absences brèves ne s'additionnent pas.
    assert!(b.a(2_000, &etat(&[])).is_empty());
    assert!(b.a(3_900, &manuel).is_empty());
}

#[test]
fn suivre_ignore_les_erreurs() {
    let mut b = Banc::actif();
    let manuel = etat(&[("a.exe", 0.9)]);
    b.a(0, &manuel);
    assert!(b.a(100, &erreur(&[])).is_empty());
    assert!(b.a(60_000, &erreur(&[])).is_empty());
    assert!(b.a(60_100, &manuel).is_empty());
    // Une erreur interrompt une absence non confirmée…
    b.a(61_000, &etat(&[]));
    b.a(61_100, &erreur(&[]));
    assert!(b.a(70_000, &manuel).is_empty());
    // … mais pas une absence déjà confirmée.
    b.a(71_000, &etat(&[]));
    b.a(75_000, &erreur(&[]));
    assert_eq!(b.a(75_100, &manuel), [volume("a.exe", 0.5)]);
    // Une application apparue pendant une erreur est réglée ensuite.
    let avec_b = [("a.exe", 0.9), ("b.exe", 0.9)];
    assert!(b.a(76_000, &erreur(&avec_b)).is_empty());
    assert_eq!(b.a(76_100, &etat(&avec_b)), [volume("b.exe", 0.5)]);
}

#[test]
fn demarrage_ne_touche_pas_aux_presentes() {
    let mut b = Banc::recharge();
    assert!(b.a(0, &etat(&[])).is_empty());
    assert!(b.a(50, &erreur(&[("a.exe", 1.0)])).is_empty());
    assert!(b.a(100, &etat(&[("a.exe", 1.0)])).is_empty());
    assert_eq!(b.a(200, &etat(&[("a.exe", 1.0), ("b.exe", 1.0)])), [volume("b.exe", 0.5)]);
}

#[test]
fn demarrage_vraiment_vide() {
    let mut b = Banc::recharge();
    assert!(b.a(0, &etat(&[])).is_empty());
    assert_eq!(b.a(5_000, &etat(&[("a.exe", 1.0)])), [volume("a.exe", 0.5)]);
}

#[test]
fn activation_et_suivi() {
    // Les pistes présentes à l'activation sont déjà réglées par activer.
    let mut b = Banc::recharge();
    assert_eq!(b.p.activer(0, &etat(&[("a.exe", 1.0)])), [volume("a.exe", 0.5)]);
    assert!(b.a(0, &etat(&[("a.exe", 1.0)])).is_empty());
    // Une piste manquante à l'activation est réglée dès son arrivée.
    assert_eq!(b.a(10, &etat(&[("a.exe", 1.0), ("b.exe", 1.0)])), [volume("b.exe", 0.5)]);
    // Sans profil actif, rien ; et ce qui est arrivé entre-temps reste connu.
    b.p.desactiver();
    assert!(b.a(5_000, &etat(&[])).is_empty());
    assert!(b.a(9_000, &etat(&[("a.exe", 1.0)])).is_empty());
}

#[test]
fn etat_initial_du_moteur_ignore() {
    // Le moteur met plus de 2 s à lire le premier véritable état.
    let mut b = Banc::recharge();
    assert!(b.a(0, &Etat::default()).is_empty());
    assert!(b.a(5_000, &Etat::default()).is_empty());
    assert!(b.a(9_000, &etat(&[("a.exe", 0.9)])).is_empty());
    assert_eq!(b.a(9_100, &etat(&[("a.exe", 0.9), ("b.exe", 0.9)])), [volume("b.exe", 0.5)]);
    // En cours de route, un tel état ne compte pas comme une absence…
    let manuel = etat(&[("a.exe", 0.9), ("b.exe", 0.9)]);
    b.a(10_000, &Etat::default());
    b.a(15_000, &Etat::default());
    assert!(b.a(20_000, &manuel).is_empty());
    // … et n'annule pas une absence déjà confirmée.
    b.a(21_000, &etat(&[("a.exe", 0.9)]));
    b.a(24_000, &Etat::default());
    assert_eq!(b.a(24_100, &manuel), [volume("b.exe", 0.5)]);
}

// --- Stockage

/// Dossier unique sous target-core, supprimé à la fin du test, même en cas d'échec.
struct Temp(PathBuf);
impl Temp {
    fn new(nom: &str) -> Self {
        let racine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target-core/tests-profils");
        let d = racine.join(format!("{nom}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Self(d)
    }
    fn avec(nom: &str, contenu: &str) -> Self {
        let t = Self::new(nom);
        fs::write(t.0.join(FICHIER), contenu).unwrap();
        t
    }
    fn stockage(&self) -> Stockage { Stockage::dans(self.0.clone()) }
    fn lire(&self, nom: &str) -> String { fs::read_to_string(self.0.join(nom)).unwrap() }
    fn fichiers(&self) -> Vec<String> {
        let mut v: Vec<_> = fs::read_dir(&self.0).unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        v.sort();
        v
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
        // Ne réussit que si plus aucun test ne s'en sert.
        let _ = fs::remove_dir(self.0.parent().unwrap());
    }
}

#[test]
fn aller_retour_et_remplacement() {
    let t = Temp::new("aller-retour");
    let s = Stockage::dans(t.0.join("sous/data"));
    assert_eq!(s.charger(), (Profils::default(), None));
    assert!(t.fichiers().is_empty(), "charger ne crée rien");
    let mut p = trois();
    p.creer("Été 0,7", &etat(&[("é.exe", 0.7), ("z.exe", 0.123_456_79)])).unwrap();
    s.enregistrer(&p).unwrap();
    assert_eq!(s.charger(), (p.clone(), None));
    p.supprimer(3);
    s.enregistrer(&p).unwrap();
    assert_eq!(s.charger(), (p, None));
    let noms: Vec<_> = fs::read_dir(t.0.join("sous/data")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(noms, [FICHIER], "aucun fichier temporaire restant");
    let json: Value = serde_json::from_str(&t.lire("sous/data/profils.json")).unwrap();
    assert_eq!(json["version"], 1);
}

#[test]
fn corrompu_mis_de_cote() {
    let cas = ["", "{", "[]", "{}", r#"{"version":1}"#, r#"{"version":0,"profils":[]}"#, r#"{"version":1,"profils":3}"#];
    for (i, contenu) in cas.iter().enumerate() {
        let t = Temp::avec(&format!("corrompu-{i}"), contenu);
        fs::write(t.0.join("profils.abime-1.json"), "ancien").unwrap();
        let (p, avertissement) = t.stockage().charger();
        assert_eq!(p, Profils::default());
        assert!(avertissement.unwrap().contains("profils.abime-2.json"));
        assert_eq!(t.fichiers(), ["profils.abime-1.json", "profils.abime-2.json"]);
        assert_eq!(t.lire("profils.abime-1.json"), "ancien");
        assert_eq!(t.lire("profils.abime-2.json"), *contenu);
    }
}

#[test]
fn enregistrer_n_ecrase_pas_un_fichier_abime() {
    let t = Temp::avec("abime", "oups");
    t.stockage().enregistrer(&trois()).unwrap();
    assert_eq!(t.lire("profils.abime-1.json"), "oups");
    assert_eq!(t.stockage().charger(), (trois(), None));
}

#[test]
fn version_future_intacte() {
    let contenu = r#"{"version":2,"autre":true}"#;
    let t = Temp::avec("futur", contenu);
    let s = t.stockage();
    let (p, avertissement) = s.charger();
    assert_eq!(p, Profils::default());
    assert!(avertissement.unwrap().contains("plus récente"));
    assert!(s.enregistrer(&trois()).unwrap_err().contains("plus récente"));
    assert_eq!(t.fichiers(), [FICHIER]);
    assert_eq!(t.lire(FICHIER), contenu);
}

#[test]
fn valeurs_nettoyees() {
    let long = "x".repeat(50);
    let contenu = format!(r#"{{"version":1,"actif":3,"profils":[
        {{"nom":" Jeu ","niveaux":{{"a":{{"volume":7,"muet":true}},"b":{{"volume":-1,"muet":false}},
            "c":{{"volume":null,"muet":false}},"d":{{"volume":0.5}},"":{{"volume":1,"muet":false}},"e":3}}}},
        "n'importe quoi",
        {{"nom":"JEU","niveaux":{{}}}},
        {{"nom":"  ","niveaux":{{}}}},
        {{"niveaux":{{}}}},
        {{"nom":"{long}","niveaux":{{}}}},
        {{"nom":"{long}","niveaux":{{}}}}]}}"#);
    let t = Temp::avec("nettoyage", &contenu);
    let s = t.stockage();
    let (p, avertissement) = s.charger();
    assert!(avertissement.unwrap().contains("corrigés"));
    let suite = "x".repeat(36) + " (2)";
    assert_eq!(noms(&p), ["Jeu", "JEU (2)", "Profil sans nom", "Profil sans nom (2)", &long[..40], &suite]);
    assert_eq!(p.actif(), Some(2), "l'actif suit son profil malgré l'entrée retirée");
    let n: Vec<_> = p.liste()[0].niveaux.iter().map(|(c, n)| (c.as_str(), n.volume, n.muet)).collect();
    assert_eq!(n, [("a", 1.0, true), ("b", 0.0, false), ("d", 0.5, false)]);
    s.enregistrer(&p).unwrap();
    assert_eq!(s.charger(), (p, None));
}

#[test]
fn contenu_corrige_copie_avant_reecriture() {
    // « niveau » au lieu de « niveaux » : le profil Jeu est ignoré au chargement.
    let contenu = r#"{"version":1,"actif":0,"profils":[
        {"nom":"A","niveaux":{"a.exe":{"volume":0.5,"muet":false}}},
        {"nom":"Jeu","niveau":{"b.exe":{"volume":0.3,"muet":false}}}]}"#;
    let t = Temp::avec("copie", contenu);
    fs::write(t.0.join("profils.abime-1.json"), "ancien").unwrap();
    let s = t.stockage();
    let (p, avertissement) = s.charger();
    assert_eq!(noms(&p), ["A"]);
    assert_eq!(t.lire(FICHIER), contenu, "charger ne modifie pas l'original");
    // Un seul exemplaire, même après plusieurs enregistrements.
    s.enregistrer(&p).unwrap();
    s.enregistrer(&trois()).unwrap();
    assert_eq!(t.fichiers(), ["profils.abime-1.json", "profils.abime-2.json", FICHIER]);
    assert_eq!(t.lire("profils.abime-1.json"), "ancien");
    assert_eq!(t.lire("profils.abime-2.json"), contenu);
    assert!(avertissement.unwrap().contains("profils.abime-2.json"));
    assert_eq!(s.charger(), (trois(), None));
}

#[test]
fn temporaires_orphelins_nettoyes() {
    let t = Temp::new("orphelins");
    let poser = |nom: &str, age: u64| {
        let f = fs::File::create(t.0.join(nom)).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(age)).unwrap();
    };
    poser("profils.json.1234-0.tmp", 7200);
    poser("profils.json.4294967295-12.tmp", 7200);
    let gardes = [
        "autre.json.1-2.tmp", "profils.json.-1.tmp", "profils.json.1-+2.tmp", "profils.json.1-2-3.tmp",
        "profils.json.1-2.tmp.bak", "profils.json.12.tmp", "profils.json.a-1.tmp", "profils.json.tmp",
    ];
    for nom in gardes { poser(nom, 7200); }
    // Peut-être en cours d'écriture par une autre instance.
    poser("profils.json.77-0.tmp", 60);
    t.stockage().enregistrer(&trois()).unwrap();
    let mut attendus = gardes.map(str::to_owned).to_vec();
    attendus.extend([FICHIER.to_owned(), "profils.json.77-0.tmp".to_owned()]);
    attendus.sort();
    assert_eq!(t.fichiers(), attendus);
}

#[test]
fn actif_invalide_oublie_et_marque_utf8_acceptee() {
    for actif in ["1", "-1", "\"x\""] {
        let t = Temp::avec("actif", &format!(r#"{{"version":1,"actif":{actif},"profils":[{{"nom":"A","niveaux":{{}}}}]}}"#));
        let (p, avertissement) = t.stockage().charger();
        assert_eq!((p.actif(), p.liste().len()), (None, 1));
        assert!(avertissement.is_some());
    }
    let t = Temp::avec("bom", "\u{feff}{\"version\":1,\"actif\":null,\"profils\":[]}");
    assert_eq!(t.stockage().charger(), (Profils::default(), None));
}

#[test]
fn dossier_non_inscriptible() {
    let t = Temp::new("bloque");
    let obstacle = t.0.join("data");
    fs::write(&obstacle, "je suis un fichier").unwrap();
    let message = Stockage::dans(obstacle.clone()).enregistrer(&trois()).unwrap_err();
    assert!(message.starts_with("Impossible d'enregistrer les profils"), "{message}");
    assert_eq!(t.lire("data"), "je suis un fichier");
}

#[test]
fn fichier_illisible_puis_accessible_est_garde() {
    // Un dossier nommé profils.json : lecture impossible, sans que le fichier soit abîmé.
    let t = Temp::new("illisible");
    let chemin = t.0.join(FICHIER);
    fs::create_dir(&chemin).unwrap();
    let s = t.stockage();
    assert!(s.charger().1.unwrap().contains("Impossible de lire"));
    assert!(s.enregistrer(&trois()).is_err());
    // Le vrai fichier redevient accessible : il est conservé à part, pas écrasé.
    fs::remove_dir(&chemin).unwrap();
    let bon = r#"{"version":1,"actif":null,"profils":[]}"#;
    fs::write(&chemin, bon).unwrap();
    s.enregistrer(&trois()).unwrap();
    assert_eq!(t.lire("profils.abime-1.json"), bon);
    s.enregistrer(&trois()).unwrap();
    assert_eq!(t.fichiers(), ["profils.abime-1.json", FICHIER]);
}

#[test]
fn aucun_ne_fait_rien() {
    let s = Stockage::aucun();
    s.enregistrer(&trois()).unwrap();
    assert_eq!(s.charger(), (Profils::default(), None));
}

#[test]
fn a_cote_de_l_exe_vise_data() {
    let Lieu::Dossier(d) = Stockage::a_cote_de_l_exe().lieu else { panic!() };
    assert_eq!(d, std::env::current_exe().unwrap().with_file_name("data"));
}

#[cfg(windows)]
#[test]
fn fichier_verrouille_par_un_autre_programme() {
    use std::os::windows::fs::OpenOptionsExt;
    let t = Temp::new("verrou");
    let s = t.stockage();
    s.enregistrer(&trois()).unwrap();
    let avant = t.lire(FICHIER);
    // 0 : lecture refusée aux autres ; 1 : lecture permise, remplacement refusé.
    for partage in [0, 1] {
        let verrou = fs::OpenOptions::new().read(true).share_mode(partage).open(t.0.join(FICHIER)).unwrap();
        assert!(s.enregistrer(&Profils::default()).unwrap_err().starts_with("Impossible d'enregistrer"));
        assert_eq!(s.charger().1.is_some(), partage == 0);
        drop(verrou);
        assert_eq!(t.fichiers(), [FICHIER], "aucun fichier temporaire restant");
        assert_eq!(t.lire(FICHIER), avant);
    }
}

#[cfg(windows)]
#[test]
fn echec_d_ecriture_sans_copies_accumulees() {
    use std::os::windows::fs::OpenOptionsExt;
    let contenu = r#"{"version":1,"actif":null,"profils":[3]}"#;
    let t = Temp::avec("echec-copie", contenu);
    let s = t.stockage();
    let verrou = fs::OpenOptions::new().read(true).share_mode(1).open(t.0.join(FICHIER)).unwrap();
    for _ in 0..2 { assert!(s.enregistrer(&trois()).is_err()); }
    drop(verrou);
    assert_eq!(t.fichiers(), [FICHIER]);
    assert_eq!(t.lire(FICHIER), contenu);
    s.enregistrer(&trois()).unwrap();
    assert_eq!(t.lire("profils.abime-1.json"), contenu);
}

#[cfg(windows)]
#[test]
fn dossier_sans_droit_d_ecriture() {
    let t = Temp::new("droits");
    let icacls = |args: &[&str]| {
        assert!(std::process::Command::new("icacls").arg(&t.0).args(args).output().unwrap().status.success());
    };
    // S-1-1-0 : tout le monde ; WD : création de fichiers.
    icacls(&["/deny", "*S-1-1-0:(WD)"]);
    let resultat = t.stockage().enregistrer(&trois());
    icacls(&["/remove:d", "*S-1-1-0"]);
    assert!(resultat.unwrap_err().contains("accès refusé"));
    assert!(t.fichiers().is_empty());
}
