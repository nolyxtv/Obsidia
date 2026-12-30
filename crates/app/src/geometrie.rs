//! Taille de l'éclat d'obsidienne : partagée entre l'interface et l'icône (build.rs).
//! Repère normalisé, y vers le bas, hauteur de -1 à 1.

pub type P = [f32; 2];

pub const POINTS: [P; 13] = [
    [0.10, -1.00],  // 0 pointe haute
    [0.38, -0.52],  // 1
    [0.56, -0.02],  // 2
    [0.40, 0.46],   // 3
    [0.14, 0.96],   // 4 pointe basse
    [-0.22, 0.66],  // 5
    [-0.52, 0.22],  // 6
    [-0.44, -0.34], // 7
    [-0.14, -0.74], // 8
    [0.06, -0.44],  // 9 intérieurs
    [0.16, 0.14],   // 10
    [-0.20, 0.08],  // 11
    [0.02, 0.54],   // 12
];

/// Nombre de points de la silhouette (les premiers de `POINTS`).
pub const CONTOUR: usize = 9;

pub struct Facette {
    pub sommets: &'static [usize],
    /// Reflet du verre noir, 0 = noir profond, 1 = éclat clair.
    pub reflet: f32,
    /// Angle (radians) du dégradé de reflet.
    pub angle: f32,
}

const fn f(sommets: &'static [usize], reflet: f32, angle: f32) -> Facette {
    Facette { sommets, reflet, angle }
}

/// Du bas vers le haut : le niveau du micro les allume dans cet ordre.
pub const FACETTES: [Facette; 10] = [
    f(&[12, 4, 5], 0.10, 0.6),
    f(&[3, 4, 12], 0.34, 2.4),
    f(&[11, 12, 5, 6], 0.20, 3.6),
    f(&[2, 3, 12, 10], 0.07, 1.2),
    f(&[9, 10, 12, 11], 0.52, -1.9),
    f(&[7, 9, 11, 6], 0.12, 0.3),
    f(&[1, 2, 10, 9], 0.24, -0.5),
    f(&[7, 8, 9], 0.42, -2.3),
    f(&[0, 1, 9], 0.10, 1.9),
    f(&[8, 0, 9], 0.78, -1.2),
];

pub fn centre(facette: &Facette) -> P {
    let n = facette.sommets.len() as f32;
    let (x, y) = facette
        .sommets
        .iter()
        .fold((0.0, 0.0), |(x, y), &i| (x + POINTS[i][0], y + POINTS[i][1]));
    [x / n, y / n]
}

/// Sommets de la facette `i`, écartée du cœur de `ecart` (0 = éclat fermé).
pub fn ecartee(i: usize, ecart: f32) -> Vec<P> {
    let facette = &FACETTES[i];
    let c = centre(facette);
    let longueur = (c[0] * c[0] + c[1] * c[1]).sqrt().max(0.001);
    // Les facettes du bord partent plus loin que celle du milieu.
    let pas = ecart * (0.35 + longueur);
    let (dx, dy) = (c[0] / longueur * pas, c[1] / longueur * pas);
    let (sin, cos) = (ecart * 0.5 * if i % 2 == 0 { 1.0 } else { -1.0 }).sin_cos();
    facette
        .sommets
        .iter()
        .map(|&s| {
            let (x, y) = (POINTS[s][0] - c[0], POINTS[s][1] - c[1]);
            [c[0] + dx + x * cos - y * sin, c[1] + dy + x * sin + y * cos]
        })
        .collect()
}

pub fn contient(polygone: &[P], p: P) -> bool {
    let (mut pos, mut neg) = (false, false);
    for i in 0..polygone.len() {
        let (a, b) = (polygone[i], polygone[(i + 1) % polygone.len()]);
        let v = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
        pos |= v > 0.0;
        neg |= v < 0.0;
    }
    !(pos && neg)
}

/// Couleur du verre à la position `p` d'une facette, en sRGB.
pub fn verre(facette: &Facette, p: P) -> [f32; 3] {
    let c = centre(facette);
    let (sin, cos) = facette.angle.sin_cos();
    let t = (((p[0] - c[0]) * cos + (p[1] - c[1]) * sin) * 2.2 + 0.5).clamp(0.0, 1.0);
    let v = facette.reflet * t * t;
    [9.0 + 170.0 * v, 9.0 + 176.0 * v, 12.0 + 184.0 * v]
}

/// Couleur de la braise : 0 = bord rouge sombre, 1 = cœur presque blanc.
pub fn braise(t: f32) -> [f32; 3] {
    const ETAPES: [[f32; 3]; 4] =
        [[122.0, 20.0, 4.0], [226.0, 62.0, 10.0], [255.0, 140.0, 38.0], [255.0, 226.0, 160.0]];
    let x = t.clamp(0.0, 1.0) * 3.0;
    let i = (x as usize).min(2);
    let k = x - i as f32;
    std::array::from_fn(|c| ETAPES[i][c] + (ETAPES[i + 1][c] - ETAPES[i][c]) * k)
}
