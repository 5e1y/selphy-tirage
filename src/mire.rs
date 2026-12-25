//! La mire, sans photo : règles dont le 0 est le bord fini théorique, 21 gris, primaires, noir et gris moyen (128).
//! Le temps 1 l'imprime sans décalage : ses règles donnent la position absolue du papier. La vérification l'imprime
//! avec le décalage : toute la feuille se translate, et les règles doivent alors indiquer environ 0.

use std::sync::OnceLock;

use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont, point};

use crate::engine::{PATCHES, Page, Rgb, patch_level};
use crate::i18n::tr;

const INK: [u8; 3] = [0, 0, 0];
const WHITE: [u8; 3] = [255, 255, 255];

/// Les primaires et leur initiale dans la langue de l'app : R, V, B, C, M, J en français, R, G, B, C, M, Y en anglais et en japonais.
fn primaries() -> [(String, [u8; 3]); 6] {
    [
        ("R".into(), [255, 0, 0]),
        (tr("V"), [0, 255, 0]),
        ("B".into(), [0, 0, 255]),
        ("C".into(), [0, 255, 255]),
        ("M".into(), [255, 0, 255]),
        (tr("J"), [255, 255, 0]),
    ]
}

/// La police japonaise de macOS : Inter n'a ni kana ni kanji, et un nom de calibrage peut en contenir dans toute langue.
const JAPANESE_FONT: &str = "/System/Library/Fonts/ヒラギノ角ゴシック W4.ttc";

fn japanese_font() -> Option<FontRef<'static>> {
    static BYTES: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    let bytes = BYTES.get_or_init(|| std::fs::read(JAPANESE_FONT).ok()).as_deref()?;
    FontRef::try_from_slice_and_index(bytes, 0).ok()
}

struct Canvas<'a> {
    sheet: Rgb,
    font: FontRef<'a>,
    /// Prend la main, caractère par caractère, là où `font` n'a pas de dessin.
    fallback: Option<FontRef<'a>>,
}

#[derive(Clone, Copy)]
enum Anchor {
    Left,
    Middle,
}

impl<'a> Canvas<'a> {
    /// Un aplat aux bords entiers : ses pixels portent exactement sa couleur.
    fn rect(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, colour: [u8; 3]) {
        let clamp = |v: f64, max: usize| v.round().clamp(0.0, max as f64) as usize;
        let (x0, x1) = (clamp(x0, self.sheet.width), clamp(x1, self.sheet.width));
        let (y0, y1) = (clamp(y0, self.sheet.height), clamp(y1, self.sheet.height));
        for y in y0..y1 {
            for x in x0..x1 {
                let at = (y * self.sheet.width + x) * 3;
                self.sheet.px[at..at + 3].copy_from_slice(&colour);
            }
        }
    }

    fn outline(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, weight: f64, colour: [u8; 3]) {
        self.rect(x0, y0, x1, y0 + weight, colour);
        self.rect(x0, y1 - weight, x1, y1, colour);
        self.rect(x0, y0, x0 + weight, y1, colour);
        self.rect(x1 - weight, y0, x1, y1, colour);
    }

    fn blend(&mut self, x: i64, y: i64, cover: f32, colour: [u8; 3]) {
        if x < 0 || y < 0 || x >= self.sheet.width as i64 || y >= self.sheet.height as i64 {
            return;
        }
        let at = (y as usize * self.sheet.width + x as usize) * 3;
        for (c, target) in colour.iter().enumerate() {
            let value = self.sheet.px[at + c] as f32;
            self.sheet.px[at + c] = (value + (*target as f32 - value) * cover.clamp(0.0, 1.0)).round() as u8;
        }
    }

    /// La police qui sait dessiner ce caractère.
    fn font_for(&self, ch: char) -> &FontRef<'a> {
        match &self.fallback {
            Some(other) if self.font.glyph_id(ch) == GlyphId(0) && other.glyph_id(ch) != GlyphId(0) => other,
            _ => &self.font,
        }
    }

    fn glyphs(&mut self, text: &str, x: f64, baseline: f64, size: f32, colour: [u8; 3]) {
        let mut pen = x as f32;
        let mut previous: Option<(char, GlyphId)> = None;
        for ch in text.chars() {
            let font = self.font_for(ch).clone();
            let scaled = font.as_scaled(PxScale::from(size));
            let id = scaled.glyph_id(ch);
            // Le crénage n'a de sens qu'entre deux caractères de la même police.
            if let Some((_, last)) = previous.filter(|(last, _)| std::ptr::eq(self.font_for(*last), self.font_for(ch))) {
                pen += scaled.kern(last, id);
            }
            let glyph = id.with_scale_and_position(size, point(pen, baseline as f32));
            if let Some(outlined) = font.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                outlined.draw(|gx, gy, cover| {
                    self.blend(bounds.min.x as i64 + gx as i64, bounds.min.y as i64 + gy as i64, cover, colour);
                });
            }
            pen += scaled.h_advance(id);
            previous = Some((ch, id));
        }
    }

    fn width_of(&self, text: &str, size: f32) -> f64 {
        let advance = |c: char| {
            let scaled = self.font_for(c).as_scaled(PxScale::from(size));
            scaled.h_advance(scaled.glyph_id(c))
        };
        text.chars().map(advance).sum::<f32>() as f64
    }

    /// `y` est le milieu de la ligne ; `halo` détoure en blanc, pour un chiffre posé sur des traits.
    fn text(&mut self, text: &str, x: f64, y: f64, size: f32, anchor: Anchor, halo: bool) {
        let x = match anchor {
            Anchor::Left => x,
            Anchor::Middle => x - self.width_of(text, size) / 2.0,
        };
        let baseline = y + size as f64 * 0.36;
        if halo {
            for (dx, dy) in [(-2.0, 0.0), (2.0, 0.0), (0.0, -2.0), (0.0, 2.0), (-1.5, -1.5), (1.5, -1.5), (-1.5, 1.5), (1.5, 1.5)] {
                self.glyphs(text, x + dx, baseline + dy, size, WHITE);
            }
        }
        self.glyphs(text, x, baseline, size, INK);
    }
}

/// Le nom d'un bord, sur sa règle et dans l'assistant : gauche, droite, haut, bas, l'ordre des lectures.
pub fn edge_name(edge: usize) -> String {
    match edge {
        0 => tr("Gauche"),
        1 => tr("Droite"),
        2 => tr("Haut"),
        _ => tr("Bas"),
    }
}

/// Une règle : `u` part du bord théorique et entre dans le papier, `w` longe le bord.
struct Ruler<'f> {
    name: &'f str,
    at: &'f dyn Fn(f64, f64) -> (f64, f64),
    /// Sur les règles gauche et droite, les numéros s'étagent en deux lignes ; sur les autres, en deux colonnes.
    across: bool,
}

/// Les numéros en retrait : tous restent sur le papier, même ceux dont le trait est coupé. −4 à `LABEL_START`, de `LABEL_STEP` en `LABEL_STEP`.
const LABEL_START: f64 = 20.0;
const LABEL_STEP: f64 = 17.25;
const RULER_MM: i32 = 4;
const TICK_LONG: f64 = 36.0;
const TICK_SHORT: f64 = 20.0;
const FAN: f64 = 70.0;
const LABEL_SIZE: f32 = 25.0;
const NAME_SIZE: f32 = 40.0;

impl Canvas<'_> {
    /// Un trait aligné sur les axes, à la position exacte de ses extrémités.
    fn bar(&mut self, a: (f64, f64), b: (f64, f64), weight: f64) {
        let half = weight / 2.0;
        if (a.0 - b.0).abs() < 1e-6 {
            self.rect(a.0 - half, a.1.min(b.1), a.0 + half, a.1.max(b.1), INK);
        } else {
            self.rect(a.0.min(b.0), a.1 - half, a.0.max(b.0), a.1 + half, INK);
        }
    }

    /// Un trait quelconque, lissé : le lien entre une graduation et son numéro.
    fn line(&mut self, a: (f64, f64), b: (f64, f64), weight: f64) {
        let half = weight / 2.0 + 1.0;
        let (x0, x1) = ((a.0.min(b.0) - half).floor() as i64, (a.0.max(b.0) + half).ceil() as i64);
        let (y0, y1) = ((a.1.min(b.1) - half).floor() as i64, (a.1.max(b.1) + half).ceil() as i64);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length = dx * dx + dy * dy;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                let t = (((px - a.0) * dx + (py - a.1) * dy) / length).clamp(0.0, 1.0);
                let distance = ((px - a.0 - t * dx).powi(2) + (py - a.1 - t * dy).powi(2)).sqrt();
                let cover = (weight / 2.0 + 0.5 - distance) as f32;
                if cover > 0.0 {
                    self.blend(x, y, cover, INK);
                }
            }
        }
    }

    /// Une graduation tous les 0,5 mm de −4 à +4, un numéro signé par millimètre, relié à son trait.
    fn ruler(&mut self, ruler: Ruler, mm: f64) {
        let at = ruler.at;
        let span = RULER_MM as f64 * mm;
        // La règle passe sur le repère à 5 mm : on lui fait sa place.
        let (a, b) = (at(-span - 4.0, -44.0), at(14.8 * mm, TICK_LONG + FAN + 84.0));
        self.rect(a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1), WHITE);
        self.bar(at(-span, 0.0), at(span, 0.0), 1.0);
        for half in -2 * RULER_MM..=2 * RULER_MM {
            let u = half as f64 * mm / 2.0;
            let whole = half % 2 == 0;
            let weight = if half == 0 { 4.0 } else if whole { 2.0 } else { 1.0 };
            self.bar(at(u, 0.0), at(u, if whole { TICK_LONG } else { TICK_SHORT }), weight);
        }
        for value in -RULER_MM..=RULER_MM {
            let u = value as f64 * mm;
            let label_u = LABEL_START + (value + RULER_MM) as f64 * LABEL_STEP;
            let second = value.rem_euclid(2) == 1;
            let label_w = TICK_LONG + FAN + if ruler.across { if second { 44.0 } else { 16.0 } } else if second { 62.0 } else { 22.0 };
            let stop = label_w - if ruler.across { 12.0 } else { 19.0 };
            let weight = if value == 0 { 2.0 } else { 1.0 };
            self.line(at(u, TICK_LONG), at(label_u, TICK_LONG + FAN), weight);
            self.line(at(label_u, TICK_LONG + FAN), at(label_u, stop), weight);
            let label = match value {
                0 => "0".to_string(),
                v if v < 0 => format!("−{}", -v),
                v => format!("+{v}"),
            };
            let (x, y) = at(label_u, label_w);
            self.text(&label, x, y, LABEL_SIZE, Anchor::Middle, false);
        }
        let (x, y) = if ruler.across { at(9.0 * mm, -24.0) } else { at(7.0 * mm, -44.0) };
        self.text(ruler.name, x, y, 24.0, Anchor::Middle, false);
    }
}

/// `offset` translate toute la feuille, en mm, comme le fait le décalage d'une photo.
pub fn draw(page: &Page, name: &str, caption: &str, offset: (f64, f64)) -> Rgb {
    let font = FontRef::try_from_slice(include_bytes!("../fonts/Inter.ttf")).expect("Inter");
    let mut c = Canvas { sheet: Rgb::filled(page.width_px, page.height_px, 255), font, fallback: japanese_font() };
    let mm = page.px_per_mm();
    let (w, h) = (page.width_px as f64, page.height_px as f64);
    let (finished_w, finished_h) = (page.nominal_mm.0 * mm, page.nominal_mm.1 * mm);
    let (left, top) = ((w - finished_w) / 2.0 + offset.0 * mm, (h - finished_h) / 2.0 + offset.1 * mm);
    let (right, bottom) = (left + finished_w, top + finished_h);
    let (mid_x, mid_y) = (left + finished_w / 2.0, top + finished_h / 2.0);

    // Repère à 5 mm du bord fini.
    c.outline(left + 5.0 * mm, top + 5.0 * mm, right - 5.0 * mm, bottom - 5.0 * mm, 2.0, INK);

    // Règles aux milieux des côtés : 0 au bord fini théorique, positif dans le papier, négatif au-dehors.
    c.ruler(Ruler { name: &edge_name(0), at: &|u, along| (left + u, mid_y + along), across: true }, mm);
    c.ruler(Ruler { name: &edge_name(1), at: &|u, along| (right - u, mid_y + along), across: true }, mm);
    c.ruler(Ruler { name: &edge_name(2), at: &|u, along| (mid_x + along, top + u), across: false }, mm);
    c.ruler(Ruler { name: &edge_name(3), at: &|u, along| (mid_x + along, bottom - u), across: false }, mm);

    let column_left = left + 15.0 * mm;
    let column_right = right - 15.0 * mm;
    let column_w = column_right - column_left;
    let gap = 8.0;
    let mut y = top + 19.0 * mm;

    // Le nom du calibrage en tête, assez grand pour trier ses mires ; un nom long se réduit pour tenir sur la colonne.
    let name_size = (NAME_SIZE * (column_w / c.width_of(name, NAME_SIZE).max(1.0)).min(1.0) as f32).max(LABEL_SIZE);
    c.text(name, mid_x, y, name_size, Anchor::Middle, false);
    y += 32.0;
    c.text(caption, mid_x, y, 18.0, Anchor::Middle, false);
    y += 44.0;

    c.text(&tr("Gris (% de noir)"), column_left, y, 23.0, Anchor::Left, false);
    y += 24.0;
    let patch = (column_w - 6.0 * gap) / 7.0;
    for index in 0..PATCHES {
        let (row, column) = (index / 7, index % 7);
        let level = patch_level(index);
        let x0 = column_left + column as f64 * (patch + gap);
        let y0 = y + row as f64 * (patch + 34.0);
        c.rect(x0, y0, x0 + patch, y0 + patch, [level; 3]);
        c.outline(x0, y0, x0 + patch, y0 + patch, 1.0, [170; 3]);
        c.text(&(index * 5).to_string(), x0 + patch / 2.0, y0 + patch + 15.0, 18.0, Anchor::Middle, false);
    }
    y += 3.0 * (patch + 34.0) + 24.0;

    c.text(&tr("Primaires"), column_left, y, 23.0, Anchor::Left, false);
    y += 24.0;
    let swatch = (column_w - 5.0 * gap) / 6.0;
    for (index, (name, colour)) in primaries().iter().enumerate() {
        let x0 = column_left + index as f64 * (swatch + gap);
        c.rect(x0, y, x0 + swatch, y + swatch, *colour);
        c.text(name, x0 + swatch / 2.0, y + swatch + 15.0, 18.0, Anchor::Middle, false);
    }
    y += swatch + 58.0;

    let half = (column_w - gap) / 2.0;
    c.text(&tr("Noir 100"), column_left, y, 23.0, Anchor::Left, false);
    c.text(&tr("Gris moyen"), column_left + half + gap, y, 23.0, Anchor::Left, false);
    y += 24.0;
    let end = bottom - 15.0 * mm - 40.0;
    c.rect(column_left, y, column_left + half, end, [0; 3]);
    c.rect(column_left + half + gap, y, column_right, end, [128; 3]);

    c.text(&tr("Sur chaque règle, lis le chiffre relié au trait qui tombe sur le bord du papier."), mid_x, bottom - 15.0 * mm - 12.0, 18.0, Anchor::Middle, false);
    c.sheet
}
