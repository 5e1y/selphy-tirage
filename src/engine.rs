//! La chaîne d'image, portée de selphy_prep.py : format lu dans le PPD, courbe, composition, raster CUPS.

use std::path::Path;

use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use serde::{Deserialize, Serialize};

use crate::i18n::{tr, trf};

/// Réglages validés sur tirage (mires A à J). Valeur reçue par l'imprimante -> écart (R, V, B).
/// Le spool inverse exactement le RVB (mesuré), donc R, V et B pilotent directement C, M et J.
pub const PRINT_STOPS: f64 = 1.0 / 3.0;
const PRINT_NODES: [(f64, [f64; 3]); 14] = [
    (0.0, [6.0, 0.0, 4.0]),
    (12.0, [-3.0, 0.0, 6.0]),
    (30.0, [-7.0, 0.0, 9.5]),
    (46.0, [-7.0, 0.0, 9.5]),
    (76.0, [-5.0, 0.0, 7.5]),
    (93.0, [-4.4, 0.0, 7.0]),
    (128.0, [-1.0, 0.0, 3.0]),
    (191.0, [0.0, 0.0, -4.0]),
    (195.0, [0.0, -1.0, -5.2]),
    (204.0, [0.0, -1.0, -8.0]),
    (222.0, [0.0, -1.5, -13.5]),
    (234.0, [0.0, 0.0, -17.0]),
    (245.0, [0.0, 0.0, -11.0]),
    (255.0, [0.0, 0.0, 0.0]),
];
/// Les lectures de règles de la CP1300 de l'auteur (G, D, H, B) : le banc s'en sert pour simuler cette imprimante.
pub const MEASURED_READINGS: [f64; 4] = [-0.5, 0.5, -0.75, 1.1];

/// Le noir du papier, en L* par rapport au blanc du papier : le plus sombre que mesure un profil ICC de la CP1200 sur papier
/// Postcard. Le profil lui-même n'est pas dans ce dépôt, seul ce chiffre : les tables de teintes, elles, passent par le circuit
/// de l'imprimante, qui n'est pas celui-ci.
const PAPER_BLACK_L: f64 = 14.5;

/// L'aperçu sur l'écran : du papier, pas une dalle. Son blanc reste le blanc de l'écran, son noir remonte à celui du papier,
/// et le reste suit en lumière linéaire. Ne touche jamais ce qui part à l'imprimante.
pub fn paper_lut() -> [u8; 256] {
    let to_linear = |v: f64| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let to_srgb = |v: f64| if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    let black = ((PAPER_BLACK_L + 16.0) / 116.0).powi(3);
    let mut lut = [0u8; 256];
    for (value, slot) in lut.iter_mut().enumerate() {
        let linear = to_linear(value as f64 / 255.0);
        *slot = (to_srgb(black + (1.0 - black) * linear) * 255.0).round() as u8;
    }
    lut
}

/// Les paliers de la mire, de 0 (blanc) à 100 (noir), de 5 en 5.
pub const PATCHES: usize = 21;

pub fn patch_level(index: usize) -> u8 {
    (255.0 * (1.0 - index as f64 * 5.0 / 100.0)).round_ties_even() as u8
}

pub fn patch_name(index: usize) -> String {
    match index {
        0 => tr("Blanc 0"),
        20 => tr("Noir 100"),
        _ => trf("Gris {}", &[&(index * 5)]),
    }
}

/// Ce qu'on sait d'une imprimante : son écart, donc la compensation à lui appliquer.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    /// « Non calibré » : il n'écrit jamais sur lui-même, le toucher crée un autre preset.
    pub locked: bool,
    pub stops: f64,
    /// Sa courbe part de celle de l'auteur ; sinon de zéro. Les copies d'avant le calibrage parti de zéro l'ont gardé.
    pub factory: bool,
    /// Le « Réglage type », mesuré sur une CP1300 : il sert à imprimer sans calibrer, on ne calibre pas à partir de lui.
    #[serde(default)]
    pub starter: bool,
    /// Ce que la main ajoute à l'écart de l'imprimante, par palier de la mire et par canal.
    pub drifts: [[f64; 3]; PATCHES],
}

impl Preset {
    pub fn none() -> Preset {
        Preset { name: "Non calibré".into(), locked: true, stops: 0.0, factory: false, starter: false, drifts: [[0.0; 3]; PATCHES] }
    }

    /// Un calibrage neuf : aucun écart, curseurs au centre.
    pub fn blank(name: String) -> Preset {
        Preset { name, locked: false, stops: 0.0, factory: false, starter: false, drifts: [[0.0; 3]; PATCHES] }
    }

    pub fn validated() -> Preset {
        Preset { name: "Réglage type".into(), locked: false, stops: PRINT_STOPS, factory: true, starter: true, drifts: [[0.0; 3]; PATCHES] }
    }

    /// Le nom à l'écran et sur la mire. Les réglages d'usine gardent leur nom français dans les réglages, où il sert de repère,
    /// et se traduisent à l'affichage ; un nom donné par l'utilisateur ne se traduit jamais.
    pub fn shown_name(&self) -> String {
        if self.locked && self.name == Preset::none().name {
            tr("Non calibré")
        } else if self.starter && self.name == Preset::validated().name {
            tr("Réglage type")
        } else {
            self.name.clone()
        }
    }

    /// Un calibrage à l'utilisateur : ni « Non calibré » ni le réglage type.
    pub fn is_own(&self) -> bool {
        !self.locked && !self.starter
    }

    /// Le point de départ de ce preset : la courbe de l'auteur, ou zéro.
    pub fn reset(&mut self) {
        self.stops = if self.factory { PRINT_STOPS } else { 0.0 };
        self.drifts = [[0.0; 3]; PATCHES];
    }

    pub fn is_pristine(&self) -> bool {
        self.stops == (if self.factory { PRINT_STOPS } else { 0.0 }) && self.drifts.iter().flatten().all(|v| *v == 0.0)
    }

    /// La table envoyée à l'imprimante.
    pub fn lut(&self) -> Lut {
        self.model().correction
    }

    pub fn model(&self) -> Model {
        let mut model = Model { correction: identity_lut(), printer: identity_lut(), apparent: [[0.0; 256]; 3], drift: [[0.0; 3]; PATCHES] };
        for channel in 0..3 {
            let forward = Curve::new(self.stops, self.factory, channel);
            let exposure = Curve::new(self.stops, false, channel);
            // Les paliers, du noir au blanc : ce que l'imprimante sort de chacun, la main comprise.
            let levels: Vec<usize> = (0..PATCHES).rev().collect();
            let hand: Vec<f64> = levels.iter().map(|i| self.drifts[*i][channel]).collect();
            let xs: Vec<f64> = levels.iter().map(|i| forward.inverse(patch_level(*i) as f64)).collect();
            let mut ys: Vec<f64> = xs.iter().zip(&hand).map(|(x, h)| x + h).collect();
            for i in 1..ys.len() {
                ys[i] = ys[i].max(ys[i - 1]);
            }
            let still = hand.iter().all(|h| *h == 0.0);
            let mut floor = 0.0f64;
            for value in 0..256 {
                let v = value as f64;
                let source = if still { v } else { through(v, &ys, &xs) };
                floor = floor.max(forward.at(source).round_ties_even().clamp(0.0, 255.0));
                model.correction[channel][value] = floor as u8;
                model.apparent[channel][value] = if still { forward.inverse(v) } else { through(forward.inverse(v), &xs, &ys) };
            }
            for index in 0..PATCHES {
                let level = patch_level(index);
                model.drift[index][channel] = model.apparent[channel][level as usize] - exposure.inverse(level as f64);
            }
        }
        // L'écran ne descend pas sous le noir : on relève juste ce qu'il faut pour voir la teinte du noir imprimé.
        let lift = -(0..3).map(|c| model.apparent[c][0]).fold(0.0, f64::min);
        for channel in 0..3 {
            let mut floor = 0.0f64;
            for value in 0..256 {
                let shown = lift + model.apparent[channel][value] * (255.0 - lift) / 255.0;
                floor = floor.max(shown.round_ties_even().clamp(0.0, 255.0));
                model.printer[channel][value] = floor as u8;
            }
        }
        model
    }
}

/// Ce que les réglages disent de l'imprimante, et ce qu'on lui envoie pour la compenser.
pub struct Model {
    /// La compensation : valeur voulue -> valeur à envoyer.
    pub correction: Lut,
    /// La simulation à l'écran : valeur reçue -> ce qui se voit sur le papier.
    pub printer: Lut,
    /// La même, avant sa mise à l'échelle de l'écran : elle peut passer sous 0.
    pub apparent: [[f64; 256]; 3],
    /// L'écart de teinte de chaque palier, l'exposition mise à part.
    pub drift: [[f64; 3]; PATCHES],
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub fill: bool,
    pub border: f64,
    pub per_side: bool,
    /// Haut, droite, bas, gauche, tels que la photo s'affiche.
    pub sides: [f64; 4],
    pub border_black: bool,
    pub offset_x: f64,
    pub offset_y: f64,
    /// G, D, H, B lus sur la mire imprimée sans décalage.
    pub readings: [f64; 4],
    /// Le premier est toujours « Non calibré ».
    pub presets: Vec<Preset>,
    pub active: usize,
    /// Le dernier vrai preset choisi : il simule l'imprimante quand « Non calibré » est actif.
    pub reference: usize,
    /// L'utilisateur a calibré ou passé : la bienvenue ne revient plus.
    pub onboarded: bool,
    /// Les lectures sont celles qu'il a tapées.
    pub edges_measured: bool,
    /// Le dernier modèle vu : son PPD donne la feuille, même imprimante débranchée.
    pub printer: String,
    /// La langue de l'app, « fr » ou « en » ; vide, c'est celle du système.
    pub language: String,
    /// Calibrage, cadrage, marges, fond : ce qui s'applique à toutes les images plutôt qu'à la seule sélectionnée.
    #[serde(deserialize_with = "apply_flags")]
    pub apply_all: [bool; 4],
}

/// Un fichier écrit avant qu'une partie n'existe a moins de cases : les manquantes s'appliquent à toutes.
fn apply_flags<'de, D: serde::Deserializer<'de>>(reader: D) -> Result<[bool; 4], D::Error> {
    let mut flags = [true; 4];
    for (slot, value) in flags.iter_mut().zip(Vec::<bool>::deserialize(reader)?) {
        *slot = value;
    }
    Ok(flags)
}

pub const APPLY_PRESET: usize = 0;
pub const APPLY_FILL: usize = 1;
pub const APPLY_MARGINS: usize = 2;
pub const APPLY_BACKGROUND: usize = 3;

/// Les marges d'une image : ce que couvre leur case.
#[derive(Clone, PartialEq)]
pub struct MarginSet {
    pub border: f64,
    pub per_side: bool,
    pub sides: [f64; 4],
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            fill: true,
            border: 0.0,
            per_side: false,
            sides: [0.0; 4],
            border_black: false,
            // Rien sur les bords tant qu'ils ne sont pas mesurés : le décalage de l'auteur ne vaut pas pour une autre imprimante.
            offset_x: 0.0,
            offset_y: 0.0,
            readings: [0.0; 4],
            presets: vec![Preset::none(), Preset::validated()],
            active: 1,
            reference: 1,
            onboarded: false,
            edges_measured: false,
            printer: "CP1300".to_string(),
            language: String::new(),
            apply_all: [true; 4],
        }
    }
}

impl Settings {
    /// Un fichier retouché à la main ne doit pas pouvoir casser les indices ni le preset verrouillé.
    pub fn normalised(mut self) -> Settings {
        if !self.presets.first().is_some_and(|p| p.locked) {
            self.presets.insert(0, Preset::none());
        }
        // Il portait un autre nom avant : c'est le menu qui permet d'imprimer sans calibrage.
        self.presets[0].name = Preset::none().name;
        for preset in &mut self.presets[1..] {
            preset.locked = false;
            // Ses anciens noms, s'il n'a pas été renommé : il vient d'une autre imprimante, ni « validé » ni « de départ ».
            if preset.factory && ["Calibrage validé", "Calibrage de départ"].contains(&preset.name.as_str()) {
                preset.name = Preset::validated().name;
            }
        }
        // Les fichiers d'avant le marqueur : l'origine est le premier preset factory intact qui n'est pas une copie nommée.
        if !self.presets.iter().any(|p| p.starter) {
            let origin = self.presets.iter().position(|p| p.factory && p.is_pristine() && !p.name.starts_with("Mon imprimante"));
            match origin {
                Some(index) => self.presets[index].starter = true,
                None => {
                    self.presets.insert(1, Preset::validated());
                    if self.active >= 1 {
                        self.active += 1;
                    }
                    if self.reference >= 1 {
                        self.reference += 1;
                    }
                }
            }
        }
        if self.active >= self.presets.len() {
            self.active = 0;
        }
        if self.reference >= self.presets.len() || self.reference == 0 {
            self.reference = if self.presets.len() > 1 { 1 } else { 0 };
        }
        self
    }

    pub fn active_preset(&self) -> &Preset {
        &self.presets[self.active]
    }

    /// Ce qui simule l'imprimante à l'impression : « Non calibré » ne sait rien d'elle, son voisin si.
    pub fn simulating(&self) -> &Preset {
        if self.active_preset().locked { &self.presets[self.reference] } else { self.active_preset() }
    }

    pub fn margin_set(&self) -> MarginSet {
        MarginSet { border: self.border, per_side: self.per_side, sides: self.sides }
    }

    pub fn set_margin_set(&mut self, set: MarginSet) {
        self.border = set.border;
        self.per_side = set.per_side;
        self.sides = set.sides;
    }

    pub fn margins(&self) -> [f64; 4] {
        if self.per_side { self.sides } else { [self.border; 4] }
    }

    /// Où est le papier sur la feuille d'après les lectures : (G − D) / 2, (H − B) / 2.
    pub fn paper_offset(&self) -> (f64, f64) {
        let [g, d, h, b] = self.readings;
        ((g - d) / 2.0, (h - b) / 2.0)
    }

    /// Un nom libre, dans la langue du moment : « Mon imprimante », « Mon imprimante 2 »… Une fois donné, c'est le nom de l'utilisateur.
    pub fn fresh_name(&self) -> String {
        (1..).map(|n| if n == 1 { tr("Mon imprimante") } else { trf("Mon imprimante {}", &[&n]) }).find(|name| self.presets.iter().all(|p| p.name != *name)).expect("un nom libre")
    }
}

pub type Lut = [[u8; 256]; 3];

pub fn identity_lut() -> Lut {
    let mut lut = [[0u8; 256]; 3];
    for channel in &mut lut {
        for (value, slot) in channel.iter_mut().enumerate() {
            *slot = value as u8;
        }
    }
    lut
}

/// Éclaircit le gris 128 de `stops` diaphs en lumière, noir et blanc restant fixes.
pub fn stops_curve(stops: f64, value: f64) -> f64 {
    if stops == 0.0 {
        return value;
    }
    let to_linear = |v: f64| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let to_srgb = |v: f64| if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    let mid = 128.0 / 255.0;
    let target = to_srgb((to_linear(mid) * 2f64.powf(stops)).min(1.0));
    let gamma = mid.ln() / target.ln();
    255.0 * (value / 255.0).powf(1.0 / gamma)
}

/// Comme np.interp pour un calibrage : `xs` croissant, et le dernier écart prolongé au-delà des bornes.
fn through(x: f64, xs: &[f64], ys: &[f64]) -> f64 {
    let last = xs.len() - 1;
    if x <= xs[0] {
        return x + ys[0] - xs[0];
    }
    if x >= xs[last] {
        return x + ys[last] - xs[last];
    }
    for i in 1..=last {
        if x <= xs[i] {
            let run = xs[i] - xs[i - 1];
            return if run > 0.0 { ys[i - 1] + (x - xs[i - 1]) * (ys[i] - ys[i - 1]) / run } else { ys[i] };
        }
    }
    x
}

fn factory_delta(base: f64, channel: usize) -> f64 {
    let (first, last) = (PRINT_NODES[0], PRINT_NODES[PRINT_NODES.len() - 1]);
    if base <= first.0 {
        return first.1[channel];
    }
    if base > last.0 {
        return last.1[channel];
    }
    for pair in PRINT_NODES.windows(2) {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        if base <= x1 {
            return (y1[channel] - y0[channel]) / (x1 - x0) * (base - x0) + y0[channel];
        }
    }
    last.1[channel]
}

/// La compensation d'un canal, tabulée : valeur voulue -> valeur à envoyer, avant retouche.
struct Curve {
    values: [f64; 256],
    /// Les mêmes rendues croissantes : l'inverse en a besoin.
    rising: [f64; 256],
}

impl Curve {
    fn new(stops: f64, factory: bool, channel: usize) -> Curve {
        let (mut values, mut rising) = ([0.0; 256], [0.0; 256]);
        for value in 0..256 {
            let base = stops_curve(stops, value as f64);
            values[value] = base + if factory { factory_delta(base, channel) } else { 0.0 };
            rising[value] = if value == 0 { values[0] } else { values[value].max(rising[value - 1]) };
        }
        Curve { values, rising }
    }

    fn at(&self, x: f64) -> f64 {
        let x = x.clamp(0.0, 255.0);
        let low = x.floor() as usize;
        if low >= 255 {
            return self.values[255];
        }
        let t = x - low as f64;
        if t == 0.0 { self.values[low] } else { self.values[low] + (self.values[low + 1] - self.values[low]) * t }
    }

    /// Ce que l'imprimante sort quand elle reçoit `v` : l'inverse de la compensation, prolongé hors de ses bornes.
    fn inverse(&self, v: f64) -> f64 {
        if v <= self.rising[0] {
            return v - self.rising[0];
        }
        if v >= self.rising[255] {
            return 255.0 + v - self.rising[255];
        }
        let high = self.rising.partition_point(|y| *y <= v).min(255);
        let low = high - 1;
        let run = self.rising[high] - self.rising[low];
        low as f64 + if run > 0.0 { (v - self.rising[low]) / run } else { 0.0 }
    }
}

#[derive(Clone)]
pub struct Rgb {
    pub width: usize,
    pub height: usize,
    pub px: Vec<u8>,
}

impl Rgb {
    pub fn filled(width: usize, height: usize, level: u8) -> Rgb {
        Rgb { width, height, px: vec![level; width * height * 3] }
    }

    /// Quart de tour antihoraire, le sens de la composition.
    pub fn rotate_ccw(&self) -> Rgb {
        let mut out = Rgb::filled(self.height, self.width, 255);
        for y in 0..self.height {
            for x in 0..self.width {
                let (nx, ny) = (y, self.width - 1 - x);
                let (from, to) = ((y * self.width + x) * 3, (ny * out.width + nx) * 3);
                out.px[to..to + 3].copy_from_slice(&self.px[from..from + 3]);
            }
        }
        out
    }

    /// Quart de tour horaire : remet droite à l'écran une photo tournée sur la feuille.
    pub fn rotate_cw(&self) -> Rgb {
        let mut out = Rgb::filled(self.height, self.width, 255);
        for y in 0..self.height {
            for x in 0..self.width {
                let (nx, ny) = (self.height - 1 - y, x);
                let (from, to) = ((y * self.width + x) * 3, (ny * out.width + nx) * 3);
                out.px[to..to + 3].copy_from_slice(&self.px[from..from + 3]);
            }
        }
        out
    }

    pub fn apply_lut(&self, lut: &Lut) -> Rgb {
        let mut out = self.clone();
        for pixel in out.px.chunks_exact_mut(3) {
            pixel[0] = lut[0][pixel[0] as usize];
            pixel[1] = lut[1][pixel[1] as usize];
            pixel[2] = lut[2][pixel[2] as usize];
        }
        out
    }

    pub fn resized(&self, width: usize, height: usize, crop: (f64, f64, f64, f64)) -> Result<Rgb, String> {
        if (width, height) == (self.width, self.height) && crop == (0.0, 0.0, width as f64, height as f64) {
            return Ok(self.clone());
        }
        let src = ImageRef::new(self.width as u32, self.height as u32, &self.px, PixelType::U8x3).map_err(|e| e.to_string())?;
        let mut dst = Image::new(width as u32, height as u32, PixelType::U8x3);
        let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3)).crop(crop.0, crop.1, crop.2, crop.3);
        Resizer::new().resize(&src, &mut dst, &options).map_err(|e| e.to_string())?;
        Ok(Rgb { width, height, px: dst.into_vec() })
    }

    /// Pose `piece` en (x, y), ce qui sort de la feuille étant coupé.
    fn paste(&mut self, piece: &Rgb, x: i64, y: i64) {
        for row in 0..piece.height as i64 {
            let ty = y + row;
            if ty < 0 || ty >= self.height as i64 {
                continue;
            }
            let start = x.max(0);
            let end = (x + piece.width as i64).min(self.width as i64);
            if start >= end {
                continue;
            }
            let from = (row as usize * piece.width + (start - x) as usize) * 3;
            let to = (ty as usize * self.width + start as usize) * 3;
            let bytes = (end - start) as usize * 3;
            self.px[to..to + bytes].copy_from_slice(&piece.px[from..from + bytes]);
        }
    }
}

#[derive(Clone, Debug)]
pub struct Page {
    pub name: String,
    pub width_pt: f64,
    pub height_pt: f64,
    pub width_px: usize,
    pub height_px: usize,
    pub dpi: u32,
    pub nominal_mm: (f64, f64),
}

impl Page {
    /// Lit un format dans le PPD ; le fichier fait foi, rien n'est codé en dur.
    pub fn read(ppd: &Path, name: &str) -> Result<Page, String> {
        let bytes = std::fs::read(ppd).map_err(|e| trf("{} : {}", &[&ppd.display(), &e]))?;
        let text = String::from_utf8_lossy(&bytes);
        let quoted = |line: &str| -> Option<Vec<f64>> {
            let inside = line.split('"').nth(1)?;
            inside.split_whitespace().map(|v| v.parse().ok()).collect()
        };
        let mut dpi = None;
        let mut size = None;
        let mut area = None;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("*DefaultResolution:") {
                dpi = rest.trim().strip_suffix("dpi").and_then(|v| v.parse::<u32>().ok());
            } else if let Some(rest) = line.strip_prefix(&format!("*PaperDimension {name}/")) {
                let label = rest.split(':').next().unwrap_or("").to_string();
                size = quoted(line).map(|v| (label, v));
            } else if line.starts_with(&format!("*ImageableArea {name}/")) {
                area = quoted(line);
            }
        }
        let missing = || trf("Format {} introuvable dans {}", &[&name, &ppd.display()]);
        let dpi = dpi.ok_or_else(missing)?;
        let (label, dims) = size.ok_or_else(missing)?;
        let area = area.ok_or_else(missing)?;
        let (width_pt, height_pt) = (dims[0], dims[1]);
        if area != [0.0, 0.0, width_pt, height_pt] {
            return Err(trf("Zone imprimable partielle pour {} : {}", &[&name, &format!("{area:?}")]));
        }
        let nominal = nominal_from_label(&label).ok_or_else(|| trf("Taille finie absente du libellé PPD : {}", &[&label]))?;
        let nominal_mm = if width_pt > height_pt { (nominal.0.max(nominal.1), nominal.0.min(nominal.1)) } else { nominal };
        Ok(Page {
            name: name.to_string(),
            width_pt,
            height_pt,
            width_px: (width_pt / 72.0 * dpi as f64).round_ties_even() as usize,
            height_px: (height_pt / 72.0 * dpi as f64).round_ties_even() as usize,
            dpi,
            nominal_mm,
        })
    }

    pub fn px_per_mm(&self) -> f64 {
        self.dpi as f64 / 25.4
    }

    pub fn mm(&self, mm: f64) -> f64 {
        mm * self.px_per_mm()
    }

    /// Le fond perdu de chaque côté, en mm : la page du PPD moins sa taille finie.
    pub fn bleed_mm(&self) -> (f64, f64) {
        let (w, h) = self.nominal_mm;
        ((self.width_px as f64 / self.px_per_mm() - w) / 2.0, (self.height_px as f64 / self.px_per_mm() - h) / 2.0)
    }
}

fn nominal_from_label(label: &str) -> Option<(f64, f64)> {
    let end = label.find("mm")?;
    let head = &label[..end];
    let (w, h) = head.rsplit_once('x')?;
    let w: String = w.chars().rev().take_while(char::is_ascii_digit).collect::<Vec<_>>().into_iter().rev().collect();
    Some((w.parse().ok()?, h.trim().parse().ok()?))
}

/// La photo tourne si elle n'a pas le sens de la feuille.
pub fn needs_rotation(photo: &Rgb, page: &Page) -> bool {
    (photo.width > photo.height) != (page.width_px > page.height_px) && photo.width != photo.height
}

/// Le fond perdu qu'une marge nulle garde de chaque côté, au cas où le papier bouge encore un peu.
pub const SAFETY_BLEED_MM: f64 = 0.5;

/// Le retrait réel d'une marge depuis le bord fini : positive, c'est elle ; à 0, le fond perdu de sécurité ;
/// négative, ce fond perdu agrandi d'autant. Un retrait négatif sort du papier.
pub fn margin_inset(margin: f64) -> f64 {
    if margin > 0.0 { margin } else { margin - SAFETY_BLEED_MM }
}

/// Rectangle de la photo en pixels de la feuille, calé sur le bord fini et décalé avec lui.
/// Il peut dépasser de la page : ce qui en sort est coupé à la pose.
pub fn photo_box(page: &Page, margins: [f64; 4], rotated: bool, offset: (f64, f64)) -> (i64, i64, i64, i64) {
    // À l'écran la feuille est tournée d'un quart horaire : le haut affiché est sa gauche.
    let [top, right, bottom, left] = if rotated { [margins[1], margins[2], margins[3], margins[0]] } else { margins };
    let (w, h) = (page.width_px as f64, page.height_px as f64);
    let (edge_x, edge_y) = ((w - page.mm(page.nominal_mm.0)) / 2.0, (h - page.mm(page.nominal_mm.1)) / 2.0);
    let inset = |margin: f64, edge: f64| edge + page.mm(margin_inset(margin));
    let (x0, y0) = (inset(left, edge_x), inset(top, edge_y));
    let (x1, y1) = (w - inset(right, edge_x), h - inset(bottom, edge_y));
    let (dx, dy) = (page.mm(offset.0), page.mm(offset.1));
    let round = |v: f64| v.round_ties_even() as i64;
    (round(x0 + dx), round(y0 + dy), round(x1 + dx), round(y1 + dy))
}

/// La feuille composée, et si la photo y a été tournée.
pub fn compose(photo: &Rgb, page: &Page, settings: &Settings) -> Result<(Rgb, bool), String> {
    let rotated = needs_rotation(photo, page);
    let turned;
    let source = if rotated {
        turned = photo.rotate_ccw();
        &turned
    } else {
        photo
    };
    let offset = (settings.offset_x, settings.offset_y);
    let (x0, y0, x1, y1) = photo_box(page, settings.margins(), rotated, offset);
    let (box_w, box_h) = (x1 - x0, y1 - y0);
    if box_w <= 0 || box_h <= 0 {
        return Err(tr("Bordures trop grandes pour ce format"));
    }
    let (sw, sh) = (source.width as f64, source.height as f64);
    let (bw, bh) = (box_w as f64, box_h as f64);
    let placed = if settings.fill {
        // Comme ImageOps.fit : recadrage centré, puis mise à l'échelle.
        let (cw, ch) = if sw / sh >= bw / bh { (sh * bw / bh, sh) } else { (sw, sw * bh / bw) };
        source.resized(box_w as usize, box_h as usize, ((sw - cw) / 2.0, (sh - ch) / 2.0, cw, ch))?
    } else {
        let (nw, nh) = if sw / sh > bw / bh { (bw, (sh / sw * bw).round_ties_even()) } else { ((sw / sh * bh).round_ties_even(), bh) };
        source.resized(nw as usize, nh as usize, (0.0, 0.0, sw, sh))?
    };
    let ground = if settings.border_black { 0 } else { 255 };
    let mut sheet = Rgb::filled(page.width_px, page.height_px, ground);
    sheet.paste(&placed, x0 + (box_w - placed.width as i64).div_euclid(2), y0 + (box_h - placed.height as i64).div_euclid(2));
    Ok((sheet, rotated))
}

/// Un raster CUPS v3 non compressé : les pixels arrivent tels quels au filtre.
pub fn raster_bytes(image: &Rgb, page: &Page) -> Vec<u8> {
    let (width, height) = (image.width as u32, image.height as u32);
    let (page_w, page_h) = (page.width_pt.round_ties_even() as u32, page.height_pt.round_ties_even() as u32);
    let ints: [u32; 41] = [
        0, 0, 0, 0, 0, // AdvanceDistance, AdvanceMedia, Collate, CutMedia, Duplex
        page.dpi, page.dpi,
        0, 0, page_w, page_h, // ImagingBoundingBox
        0, 0, 0, // InsertSheet, Jog, LeadingEdge
        0, 0, // Margins
        0, 0, 0, 0, 0, // ManualFeed, MediaPosition, MediaWeight, MirrorPrint, NegativePrint
        1, 0, 0, // NumCopies, Orientation, OutputFaceUp
        page_w, page_h,
        0, 0, 0, // Separations, TraySwitch, Tumble
        width, height,
        0, // cupsMediaType
        8, 24, width * 3, // cupsBitsPerColor, cupsBitsPerPixel, cupsBytesPerLine
        0, 1, 1, // cupsColorOrder (chunked), cupsColorSpace (RGB), cupsCompression
        0, 0, 0, // cupsRowCount, cupsRowFeed, cupsRowStep
    ];
    let mut header = vec![0u8; 1796];
    let mut put = |at: usize, bytes: [u8; 4]| header[at..at + 4].copy_from_slice(&bytes);
    for (i, value) in ints.iter().enumerate() {
        put(256 + i * 4, value.to_be_bytes());
    }
    put(420, 3u32.to_be_bytes()); // cupsNumColors
    put(424, 1f32.to_be_bytes()); // cupsBorderlessScalingFactor
    put(428, (page.width_pt as f32).to_be_bytes()); // cupsPageSize
    put(432, (page.height_pt as f32).to_be_bytes());
    put(444, (page.width_pt as f32).to_be_bytes()); // cupsImagingBBox
    put(448, (page.height_pt as f32).to_be_bytes());
    header[1732..1732 + page.name.len()].copy_from_slice(page.name.as_bytes()); // cupsPageSizeName
    let mut out = Vec::with_capacity(4 + header.len() + image.px.len());
    out.extend_from_slice(b"RaS3");
    out.extend_from_slice(&header);
    out.extend_from_slice(&image.px);
    out
}

/// Relit l'en-tête du spool (format documenté dans backend_canonselphyneo.c).
pub fn check_spool(data: &[u8], page: &Page) -> Result<(), String> {
    if data.len() < 32 {
        return Err(tr("Spool trop court"));
    }
    let le = |at: usize| u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]) as usize;
    let (width, height) = (page.width_px, page.height_px);
    let plane = width * height;
    match data[..4] {
        // CP820 à CP1500 : un en-tête, la taille en clair, trois plans.
        [0x0f, 0, 0, 0x40] => {
            if (le(24), le(28)) != (width, height) {
                return Err(trf("Le spool ne fait pas la taille du PPD : {}x{}", &[&le(24), &le(28)]));
            }
            if data.len() - 32 != 3 * plane {
                return Err(tr("Plans du spool de taille inattendue"));
            }
        }
        // CP800, CP810, CP900 : trois plans à 16 octets d'en-tête ; la CP900 ajoute 4 octets nuls à la fin.
        [0x40, 0, 0, 1] => {
            if le(16) != plane {
                return Err(trf("Le spool ne fait pas la taille du PPD : plan de {} octets", &[&le(16)]));
            }
            if data.len() != 3 * (16 + plane) && data.len() != 3 * (16 + plane) + 4 {
                return Err(tr("Plans du spool de taille inattendue"));
            }
        }
        _ => return Err(tr("Spool invalide : en-tête inconnu")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::paper_lut;

    #[test]
    fn le_papier_releve_le_noir_et_garde_son_blanc() {
        let lut = paper_lut();
        assert_eq!(lut[255], 255);
        assert!((34..=38).contains(&lut[0]), "noir du papier : {}", lut[0]);
        assert!(lut.windows(2).all(|pair| pair[0] <= pair[1]));
    }
}
