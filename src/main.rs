//! Selphy Tirage : prépare et imprime une photo sur les Canon SELPHY, de la CP800 à la CP1500, par Gutenprint et selphy_print.

mod drivers;
mod engine;
mod fonts;
mod i18n;
mod loader;
mod mire;
mod tools;
mod update;
mod wizard;
mod worker;

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::event::WindowEvent;
use slint::{ComponentHandle, Image, Model, Rgb8Pixel, SharedPixelBuffer, SharedString, VecModel};

use engine::{APPLY_BACKGROUND, APPLY_FILL, APPLY_MARGINS, APPLY_PRESET, MarginSet, PATCHES, Page, Preset, Rgb, Settings, patch_level, patch_name};
use i18n::{tr, trf};
use worker::{Item, Job, Mode};

slint::include_modules!();

pub fn slint_image(rgb: &Rgb) -> Image {
    let buffer = SharedPixelBuffer::<Rgb8Pixel>::clone_from_slice(&rgb.px, rgb.width as u32, rgb.height as u32);
    Image::from_rgb8(buffer)
}

/// Sert les capuchons du DS, dessinés par oni-keycap.
fn serve_keycaps(window: &MainWindow) {
    use std::cell::RefCell;
    thread_local! { static CACHE: RefCell<oni_keycap::Cache<Image>> = RefCell::new(oni_keycap::Cache::new(48 << 20)); }
    let weak = window.as_weak();
    window.global::<Raster>().on_keycap(move |k| {
        let scale = weak.upgrade().map_or(1.0, |w| w.window().scale_factor());
        let c = k.albedo;
        let look = oni_keycap::Look {
            width: k.width as f64,
            height: k.height as f64,
            depth: k.depth as f64,
            albedo: [c.red(), c.green(), c.blue(), c.alpha()],
            socket: [k.socket.red(), k.socket.green(), k.socket.blue(), k.socket.alpha()],
            radius: k.radius as f64,
            face_radius: k.face_radius as f64,
            factor: k.factor as f64,
            margin: k.margin as f64,
            scale: k.scale as f64,
            level: k.level,
            shadow: k.shadow,
            rim: k.rim,
            azimuth: k.azimuth as f64,
            elevation: k.elevation as f64,
            ambient: k.ambient as f64,
            diffuse: k.diffuse as f64,
            midtone: k.midtone as f64,
            wall_top: k.wall_top as f64,
            wall_bottom: k.wall_bottom as f64,
            wall_side: k.wall_side as f64,
            rise: k.rise as f64,
            dish: k.dish as f64,
            seam_blur: k.seam_blur as f64,
            socket_rest: k.socket_rest as f64,
            socket_pressed: k.socket_pressed as f64,
            socket_softness: k.socket_softness as f64,
            scale_pressed: k.scale_pressed as f64,
            travel: k.travel as f64,
            shadow_opacity: k.shadow_opacity as f64,
            shadow_blur: k.shadow_blur as f64,
            shadow_y: k.shadow_y as f64,
            bottom_lift: k.bottom_lift as f64,
        };
        CACHE
            .with(|cache| {
                cache.borrow_mut().get(&look, scale as f64, |drawn| {
                    let buffer = SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&drawn.pixels, drawn.width, drawn.height);
                    Image::from_rgba8_premultiplied(buffer)
                })
            })
            .unwrap_or_default()
    });
}

/// Ce qu'une image garde pour elle, quand l'interrupteur de cette partie est coupé ; le reste suit les réglages communs.
#[derive(Clone, Default)]
struct PhotoCustom {
    /// Par son nom : il est unique et ne change plus, contrairement à sa place dans la liste.
    preset: Option<String>,
    fill: Option<bool>,
    margins: Option<MarginSet>,
    black: Option<bool>,
}

/// Une phrase gardée le temps qu'on la lise : elle se redit à chaque affichage, dans la langue du moment, chiffres compris.
#[derive(Clone, Default)]
pub struct Said(Option<Rc<dyn Fn() -> String>>);

impl Said {
    pub fn new(words: impl Fn() -> String + 'static) -> Said {
        Said(Some(Rc::new(words)))
    }

    pub fn text(&self) -> SharedString {
        self.0.as_ref().map_or_else(SharedString::new, |words| words().into())
    }

    pub fn clear(&mut self) {
        self.0 = None;
    }
}

struct App {
    window: slint::Weak<MainWindow>,
    settings: Settings,
    page: Option<Page>,
    photos: Vec<PathBuf>,
    selected: usize,
    /// Le temps de la session : au lancement, toutes les images repartent des réglages communs.
    customs: HashMap<PathBuf, PhotoCustom>,
    /// Le calibrage commun, gardé pendant que l'assistant règle celui de l'image affichée.
    print_preset: Option<String>,
    shown: Option<Item>,
    /// La bienvenue occupe la fenêtre : pilotes pas encore là, ou ni calibré ni passé.
    welcome: bool,
    /// L'étape : la calibration travaille sur la mire, l'impression sur les photos.
    calibrating: bool,
    /// Le temps de l'assistant, et la partie du temps des couleurs (`wizard.rs`).
    wizard: i32,
    colour_part: i32,
    /// La mire calibrée est sortie : le dernier temps peut demander si elle convient.
    verified: bool,
    /// La phrase de confirmation en tête du temps suivant.
    wizard_note: Said,
    /// Cette phrase confirme ce qui vient d'arriver ; sinon elle prévient.
    wizard_note_ok: bool,
    /// L'assistant vient de finir : le résumé est son écran de fin.
    finished: bool,
    /// Le calibrage neuf en cours de création, et celui d'où l'on venait : on peut encore y renoncer.
    new_from: Option<usize>,
    /// La grille fine a pris le relais, et les sous-étapes des couleurs déjà touchées.
    fine: bool,
    parts_touched: [bool; wizard::PARTS],
    /// « C'est bon » a été répondu à la vérification ; sinon l'écran de fin dit qu'elle n'est pas faite.
    check_passed: bool,
    /// Les bords tels que tapés : ils ne s'appliquent que complets et cohérents.
    reading_text: [String; 4],
    reading_result: Said,
    reading_bad: bool,
    /// La photo déposée en cours de route, le temps de le dire.
    pending_note: Said,
    /// Ce qui vient d'arriver à un calibrage (suppression).
    preset_event: Said,
    /// La bienvenue ne réclame plus l'imprimante.
    printer_skipped: bool,
    /// Ce que montre l'aperçu : 0 sans calibration, 1 avec. L'assistant la fixe seul ; à l'étape Imprimer, c'est la case de l'en-tête, qui ne change pas le tirage.
    view: i32,
    picked: BTreeSet<usize>,
    anchor: usize,
    dirty: bool,
    jobs: std::sync::mpsc::Sender<Job>,
    patches: Rc<VecModel<PatchCell>>,
    strip: Rc<VecModel<StripItem>>,
    preset_rows: Rc<VecModel<MenuRow>>,
    busy_print: std::sync::Arc<std::sync::atomic::AtomicBool>,
    stop_batch: std::sync::Arc<std::sync::atomic::AtomicBool>,
    refresh_status: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// Ce que le curseur des marges couvre, et ce qu'une valeur tapée peut demander.
const MARGIN_RANGE: (f64, f64) = (-6.0, 20.0);

fn settings_path() -> PathBuf {
    drivers::home().join("settings.json")
}

fn load_settings() -> Settings {
    std::fs::read(settings_path()).ok().and_then(|bytes| serde_json::from_slice::<Settings>(&bytes).ok()).unwrap_or_default().normalised()
}

/// Un nombre dans la langue de l'app, sans zéro inutile : « −0,5 », « +1,25 » en français, « −0.5 », « +1.25 » en anglais et en japonais.
fn number(value: f64, decimals: usize, sign: bool) -> String {
    let value = if value.abs() < 0.5 * 10f64.powi(-(decimals as i32)) { 0.0 } else { value };
    let mut text = format!("{value:.decimals$}");
    if text.contains('.') {
        text = text.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    let text = i18n::decimal(&text.replace('.', ",")).replace('-', "−");
    if sign && value > 0.0 { format!("+{text}") } else { text }
}

thread_local! {
    /// Les feuilles sorties de la dernière impression, et combien il y en avait : la phrase de fin se redit dans la langue choisie.
    static LAST_PRINT: std::cell::Cell<Option<(usize, usize)>> = const { std::cell::Cell::new(None) };
}

/// La phrase de fin d'une impression qui a abouti, ou qu'on a arrêtée.
fn done_words(done: usize, total: usize) -> String {
    if total == 1 {
        tr("Ta feuille est sortie. Dépose d'autres photos quand tu veux.")
    } else if done == total {
        trf("Tes {} feuilles sont sorties.", &[&total])
    } else {
        trf("Arrêté : {} feuilles sur {} sont sorties.", &[&done, &total])
    }
}

impl App {
    fn ui(&self) -> Option<MainWindow> {
        self.window.upgrade()
    }

    /// Les réglages d'une image : les communs, et ce qu'elle garde pour elle.
    fn settings_for(&self, path: &std::path::Path) -> Settings {
        let mut settings = self.settings.clone();
        if let Some(custom) = self.customs.get(path) {
            if let Some(index) = custom.preset.as_ref().and_then(|name| settings.presets.iter().position(|p| p.name == *name)) {
                settings.active = index;
                if !settings.presets[index].locked {
                    settings.reference = index;
                }
            }
            if let Some(fill) = custom.fill {
                settings.fill = fill;
            }
            if let Some(margins) = &custom.margins {
                settings.set_margin_set(margins.clone());
            }
            if let Some(black) = custom.black {
                settings.border_black = black;
            }
        }
        settings
    }

    /// Ce que l'écran montre et règle : l'image sélectionnée à l'étape Imprimer, les réglages communs sinon.
    pub fn shown_settings(&self) -> Settings {
        match self.photos.get(self.selected) {
            Some(path) if !self.calibrating => self.settings_for(path),
            _ => self.settings.clone(),
        }
    }

    /// Ce que garde l'image sélectionnée, si cette partie ne s'applique pas à toutes les images.
    fn own_custom(&mut self, part: usize) -> Option<&mut PhotoCustom> {
        if self.calibrating || self.settings.apply_all[part] {
            return None;
        }
        let path = self.photos.get(self.selected)?.clone();
        Some(self.customs.entry(path).or_default())
    }

    fn edit_margins(&mut self, change: impl FnOnce(&mut MarginSet)) {
        let mut set = self.shown_settings().margin_set();
        change(&mut set);
        match self.own_custom(APPLY_MARGINS) {
            Some(custom) => custom.margins = Some(set),
            None => self.settings.set_margin_set(set),
        }
    }

    /// Remis à toutes les images : la valeur affichée devient la commune, et plus aucune image ne garde la sienne.
    fn apply_to_all(&mut self, part: usize) {
        let shown = self.shown_settings();
        match part {
            APPLY_PRESET => {
                self.settings.active = shown.active;
                self.settings.reference = shown.reference;
            }
            APPLY_FILL => self.settings.fill = shown.fill,
            APPLY_BACKGROUND => self.settings.border_black = shown.border_black,
            _ => self.settings.set_margin_set(shown.margin_set()),
        }
        for custom in self.customs.values_mut() {
            match part {
                APPLY_PRESET => custom.preset = None,
                APPLY_FILL => custom.fill = None,
                APPLY_BACKGROUND => custom.black = None,
                _ => custom.margins = None,
            }
        }
    }

    /// La feuille d'une image telle que la série l'imprimera : ses réglages.
    fn photo_job(&self, path: &std::path::Path) -> (Item, Settings, Preset) {
        let settings = self.settings_for(path);
        let active = settings.active_preset();
        let printed = if active.locked { Preset::none() } else { active.clone() };
        (Item::Photo(path.to_path_buf()), settings, printed)
    }

    fn current(&self) -> Option<Item> {
        if self.calibrating {
            // La mire du temps 1 reste nue, pour mesurer ; la vérification porte le décalage, pour le prouver.
            let checking = self.wizard >= wizard::CHECK;
            let offset = if checking { (self.settings.offset_x, self.settings.offset_y) } else { (0.0, 0.0) };
            return Some(Item::Mire(offset, self.settings.active_preset().shown_name()));
        }
        self.photos.get(self.selected).map(|p| Item::Photo(p.clone()))
    }

    /// Le calibrage que l'assistant règle : le sien, ou tant qu'il n'en a pas, un calibrage parti de zéro, pas encore enregistré.
    pub fn working(&self) -> Preset {
        let shown = self.shown_settings();
        let active = shown.active_preset();
        if self.calibrating && !active.is_own() { Preset::blank(self.settings.fresh_name()) } else { active.clone() }
    }

    /// La vue réelle : « Non calibré » n'a rien à montrer de calibré, et la position choisie revient avec un vrai preset.
    /// L'assistant fixe seul la sienne.
    fn shown_view(&self) -> i32 {
        if !self.calibrating && self.shown_settings().active_preset().locked { 0 } else { self.view }
    }

    /// Ce que montre l'écran : le tirage, ou l'écart de l'imprimante.
    fn view_mode(&self) -> Mode {
        if self.shown_view() == 0 { Mode::Raw } else { Mode::Corrected }
    }

    /// Le preset qui part à l'imprimante : celui du menu. La case de l'en-tête ne change que l'aperçu.
    fn printed_preset(&self) -> Preset {
        if self.calibrating && self.view == 0 { Preset::none() } else { self.working() }
    }

    /// Un nouveau calibrage à l'utilisateur, parti de zéro, qui devient l'actif.
    fn start_own(&mut self) {
        let name = self.settings.fresh_name();
        self.settings.presets.push(Preset::blank(name));
        self.settings.active = self.settings.presets.len() - 1;
        self.settings.reference = self.settings.active;
    }

    /// Ni « Non calibré » ni le réglage type n'écrivent sur eux-mêmes : le premier réglage crée « Mon imprimante », parti de zéro.
    /// Il s'édite ensuite sur place, même redevenu intact : une session, un calibrage.
    pub fn editable(&mut self) -> &mut Preset {
        if !self.settings.active_preset().is_own() {
            self.start_own();
        }
        let active = self.settings.active;
        &mut self.settings.presets[active]
    }

    /// Le preset actif, pour le ramener à son repos : rien à créer pour ça.
    fn in_place(&mut self) -> &mut Preset {
        let active = self.settings.active;
        &mut self.settings.presets[active]
    }

    /// Recopie l'état vers l'interface et redemande l'aperçu.
    fn refresh(&mut self) {
        let Some(window) = self.ui() else { return };
        let ui = window.global::<Ui>();
        let shown = self.shown_settings();
        let s = &shown;
        ui.set_apply_preset(s.apply_all[APPLY_PRESET]);
        ui.set_apply_fill(s.apply_all[APPLY_FILL]);
        ui.set_apply_margins(s.apply_all[APPLY_MARGINS]);
        ui.set_apply_background(s.apply_all[APPLY_BACKGROUND]);
        ui.set_fill(s.fill);
        let margins = s.margins();
        // Par côté, le curseur se pose sur leur moyenne : le bouger les remet tous à la même valeur.
        ui.set_border((margins.iter().sum::<f64>() / 4.0) as f32);
        ui.set_side_top(margins[0] as f32);
        ui.set_side_right(margins[1] as f32);
        ui.set_side_bottom(margins[2] as f32);
        ui.set_side_left(margins[3] as f32);
        ui.set_border_black(s.border_black);
        ui.set_offset_x(s.offset_x as f32);
        ui.set_offset_y(s.offset_y as f32);
        let real = s.active_preset();
        ui.set_step(if self.calibrating { 0 } else { 1 });
        ui.set_view_raw(self.view_mode() == Mode::Raw);
        ui.set_preset_name(real.shown_name().into());
        ui.set_preset_locked(real.locked);
        ui.set_preset_own(real.is_own());
        ui.set_on_starter(real.starter);
        ui.set_active(s.active as i32);
        // Les curseurs et la grille disent ce qu'on règle.
        let active = self.working();
        ui.set_stops(-active.stops as f32);
        // L'assistant ne règle que les calibrages de l'utilisateur ; son écran d'état n'en règle aucun.
        let rows: Vec<MenuRow> = s.presets.iter().map(|p| MenuRow { text: p.shown_name().into(), enabled: !self.calibrating || self.wizard == wizard::RECAP || p.is_own(), removable: p.is_own() }).collect();
        if self.preset_rows.iter().ne(rows.iter().cloned()) {
            self.preset_rows.set_vec(rows);
        }
        let mm = |v: f64| -> SharedString {
            if v > 0.0 {
                format!("{} mm", number(v, 1, false)).into()
            } else {
                trf("Fond perdu {} mm", &[&number(-engine::margin_inset(v), 1, false)]).into()
            }
        };
        ui.set_text_border(if s.per_side { tr("Par côté").into() } else { mm(s.border) });
        ui.set_text_bleed(number(engine::SAFETY_BLEED_MM, 1, false).into());
        let typed = |v: f64| -> SharedString { number(v, 1, false).into() };
        ui.set_text_top(typed(margins[0]));
        ui.set_text_right(typed(margins[1]));
        ui.set_text_bottom(typed(margins[2]));
        ui.set_text_left(typed(margins[3]));
        ui.set_text_x(format!("{} mm", number(s.offset_x, 2, true)).into());
        ui.set_text_y(format!("{} mm", number(s.offset_y, 2, true)).into());
        ui.set_text_stops(brightness_words(-active.stops).into());
        ui.set_text_stops_note(if active.stops == 0.0 { tr("1 diaph, c'est deux fois plus ou moins de lumière.").into() } else { trf("{} diaph. 1 diaph, c'est deux fois plus ou moins de lumière.", &[&number(-active.stops, 2, true)]).into() });
        let model = active.model();
        let drift = model.drift[self.anchor];
        ui.set_text_r(tint_words(drift[0], &tr("cyan"), &tr("rouge")).into());
        ui.set_text_g(tint_words(drift[1], &tr("magenta"), &tr("vert")).into());
        ui.set_text_b(tint_words(drift[2], &tr("jaune"), &tr("bleu")).into());

        // La grille montre ce que l'imprimante sort de chaque gris : c'est elle qu'on compare au papier.
        let lut = model.printer;
        for i in 0..PATCHES {
            let level = patch_level(i) as usize;
            let cell = PatchCell {
                swatch: slint::Color::from_rgb_u8(lut[0][level], lut[1][level], lut[2][level]),
                label: SharedString::from((i * 5).to_string()),
                selected: self.picked.contains(&i),
                tweaked: active.drifts[i].iter().any(|v| *v != 0.0),
            };
            self.patches.set_row_data(i, cell);
        }
        let title = match (self.picked.first(), self.picked.last()) {
            (Some(a), Some(b)) if a != b => trf("{} à {}", &[&patch_name(*a), &(b * 5)]),
            (Some(a), _) => patch_name(*a),
            _ => String::new(),
        };
        ui.set_patch_title(title.into());
        ui.set_delta_r(drift[0] as f32);
        ui.set_delta_g(drift[1] as f32);
        ui.set_delta_b(drift[2] as f32);
        ui.set_tweaked(!active.locked && !active.is_pristine());
        let curve = |channel: usize| -> SharedString {
            let points: Vec<String> = (0..PATCHES)
                .map(|i| {
                    let delta = model.drift[i][channel];
                    format!("{} {:.2} {:.2}", if i == 0 { "M" } else { "L" }, 200.0 * i as f64 / 20.0, 20.0 - delta.clamp(-32.0, 32.0) * 20.0 / 32.0)
                })
                .collect();
            points.join(" ").into()
        };
        ui.set_curve_r(curve(0));
        ui.set_curve_g(curve(1));
        ui.set_curve_b(curve(2));

        let names = self.strip_names();
        for (i, name) in names.iter().enumerate() {
            if let Some(mut row) = self.strip.row_data(i) {
                let selected = i == self.selected;
                if row.selected != selected || row.name != name.as_str() {
                    row.selected = selected;
                    row.name = name.into();
                    self.strip.set_row_data(i, row);
                }
            }
        }
        if let Some((done, total)) = LAST_PRINT.get() {
            ui.set_done_line(done_words(done, total).into());
        }
        self.set_words();
        self.request_preview();
    }

    fn strip_names(&self) -> Vec<String> {
        self.photos.iter().map(|p| p.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())).collect()
    }

    fn request_preview(&mut self) {
        let Some(page) = self.page.clone() else { return };
        let Some(item) = self.current() else {
            self.shown = None;
            if let Some(w) = self.ui() {
                let ui = w.global::<Ui>();
                ui.set_loading(false);
                ui.set_preview(Image::default());
            }
            return;
        };
        if self.shown.as_ref() != Some(&item) {
            self.shown = Some(item.clone());
            if let Some(w) = self.ui() {
                let ui = w.global::<Ui>();
                ui.set_loading(true);
                // Dire ce qu'on attend : iCloud peut prendre plusieurs secondes, et ce n'est pas un plantage.
                let text = match &item {
                    Item::Photo(path) if loader::is_dataless(path) && !worker::is_cached(path) => {
                        let size = std::fs::metadata(path).map_or(0, |m| m.len());
                        trf("Téléchargement depuis iCloud ({} Mo)…", &[&(size / 1_000_000)])
                    }
                    _ => tr("Chargement de l'image…"),
                };
                ui.set_loading_text(text.into());
            }
        }
        // Seul le temps des couleurs imite l'imprimante telle qu'on la règle ; la mire à imprimer et à mesurer reste neutre.
        // À l'impression, le voisin de « Non calibré » prend le relais.
        let printer = if !self.calibrating {
            self.shown_settings().simulating().clone()
        } else if self.wizard == wizard::COLOURS {
            self.working()
        } else {
            Preset::none()
        };
        let _ = self.jobs.send(Job::Preview { item, settings: self.shown_settings(), printed: self.printed_preset(), printer, mode: self.view_mode(), page });
    }

    fn touched(&mut self) {
        self.dirty = true;
        self.refresh();
    }

    fn set_readings_text(&self) {
        let Some(window) = self.ui() else { return };
        let ui = window.global::<Ui>();
        let r = &self.reading_text;
        ui.set_reading_g(r[0].as_str().into());
        ui.set_reading_d(r[1].as_str().into());
        ui.set_reading_h(r[2].as_str().into());
        ui.set_reading_b(r[3].as_str().into());
    }

    fn add(&mut self, paths: Vec<PathBuf>) {
        let mut first_new = None;
        for path in paths {
            if !self.photos.contains(&path) {
                self.photos.push(path.clone());
                self.strip.push(StripItem { thumb: Image::default(), name: SharedString::new(), path: path.to_string_lossy().as_ref().into(), selected: false });
                let _ = self.jobs.send(Job::Thumb { path });
                first_new.get_or_insert(self.photos.len() - 1);
            }
        }
        // Pendant la bienvenue ou l'assistant, la photo attend son tour : on dit qu'elle est bien reçue, le temps de le lire.
        if let Some(row) = first_new {
            self.selected = row;
            if self.welcome || self.calibrating {
                self.pending_note = match self.photos.as_slice() {
                    [one] => {
                        let name = one.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                        Said::new(move || trf("{} est bien reçue : elle t'attend, tu la retrouveras à la fin.", &[&name]))
                    }
                    many => {
                        let count = many.len();
                        Said::new(move || trf("{} photos bien reçues : elles t'attendent, tu les retrouveras à la fin.", &[&count]))
                    }
                };
            }
            self.clear_done();
        }
        self.refresh();
    }

    /// « C'est imprimé » parle de la feuille qui vient de sortir : tout changement de ce qui partirait l'efface.
    pub fn clear_done(&self) {
        if let Some(w) = self.ui() {
            w.global::<Ui>().set_print_done(false);
        }
    }

    /// La feuille du modèle en cours, et ce que son fond perdu permet.
    fn load_page(&mut self) -> Result<(), String> {
        let page = drivers::page()?;
        if let Some(window) = self.ui() {
            let ui = window.global::<Ui>();
            let (bx, by) = page.bleed_mm();
            ui.set_offset_x_max(((bx * 10.0).floor() / 10.0) as f32);
            ui.set_offset_y_max(((by * 10.0).floor() / 10.0) as f32);
        }
        self.page = Some(page);
        Ok(())
    }

    fn drivers_ready(&mut self) {
        let Some(window) = self.ui() else { return };
        let ui = window.global::<Ui>();
        if !drivers::installed() {
            ui.set_installed(false);
            return;
        }
        match self.load_page() {
            Ok(()) => {
                ui.set_installed(true);
                self.welcome = !self.settings.onboarded;
                ui.set_home(self.welcome);
                self.refresh();
            }
            Err(e) => ui.set_install_error(e.into()),
        }
    }
}

/// La luminosité en mots : la valeur du curseur, négative quand le papier sort plus sombre que l'écran d'origine.
fn brightness_words(value: f64) -> String {
    let (darker, lighter) = match value.abs() {
        v if v < 0.04 => return tr("Sans écart"),
        v if v < 0.2 => (tr("À peine plus sombre"), tr("À peine plus clair")),
        v if v < 0.55 => (tr("Un peu plus sombre"), tr("Un peu plus clair")),
        v if v < 1.05 => (tr("Plus sombre"), tr("Plus clair")),
        _ => (tr("Bien plus sombre"), tr("Bien plus clair")),
    };
    if value < 0.0 { darker } else { lighter }
}

/// Une majuscule au premier caractère, qui peut tenir sur plusieurs octets.
fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or(String::new(), |first| first.to_uppercase().chain(chars).collect())
}

/// L'écart d'un canal en mots, sur les 255 niveaux de l'image. `low` et `high` sont les couleurs dans la langue de l'app.
fn tint_words(value: f64, low: &str, high: &str) -> String {
    let side = if value < 0.0 { low } else { high };
    match value.abs() {
        v if v < 0.5 => tr("Neutre"),
        v if v < 4.0 => trf("À peine {}", &[&side]),
        v if v < 10.0 => trf("Légèrement {}", &[&side]),
        v if v < 20.0 => capitalised(side),
        _ => trf("Très {}", &[&side]),
    }
}

fn is_image(path: &std::path::Path) -> bool {
    path.is_file() && !path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))
}

fn expand(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for path in paths {
        if path.is_dir() {
            let mut inside: Vec<PathBuf> = std::fs::read_dir(&path).map(|d| d.flatten().map(|e| e.path()).filter(|p| is_image(p)).collect()).unwrap_or_default();
            inside.sort();
            out.extend(inside);
        } else if is_image(&path) {
            out.push(path);
        }
    }
    out
}

/// Le modèle et ce qu'il fait, en mots. Un état que l'app ne connaît pas s'écrit tel que le backend le donne.
fn state_line(name: &str, state: &str) -> String {
    match state {
        "Idle" => trf("{} prête", &[&name]),
        "Printing YELLOW" | "Printing MAGENTA" | "Printing CYAN" | "Printing LAMINATE" | "Feeding Paper" | "Sending spool data" => trf("{} occupée", &[&name]),
        "Waiting for printer idle" | "Waiting for printer acknowledgement" => trf("{} occupée", &[&name]),
        other => format!("{name} {other}"),
    }
}

/// L'étape du tirage en mots, et la part faite : la feuille passe quatre fois. −1 tant qu'aucune couleur n'est posée.
fn print_words(state: &str) -> (String, f32) {
    match state {
        // Les deux familles de backend ne nomment pas leurs étapes pareil.
        "Printing YELLOW" | "Sending YELLOW plane" => (tr("Le jaune…"), 0.25),
        "Printing MAGENTA" | "Sending MAGENTA plane" => (tr("Le magenta…"), 0.5),
        "Printing CYAN" | "Sending CYAN plane" => (tr("Le cyan…"), 0.75),
        "Printing LAMINATE" | "Sending CP900 Footer" | "All data sent to printer!" => (tr("Le vernis…"), 1.0),
        "Génération du spool" => (tr("Préparation de la feuille…"), -1.0),
        "Sending spool data" => (tr("Envoi à l'imprimante…"), -1.0),
        "Feeding Paper" => (tr("La feuille avance…"), -1.0),
        "Waiting for printer idle" | "Waiting for printer acknowledgement" | "Idle" => (tr("L'imprimante se prépare…"), -1.0),
        _ => (tr("L'imprimante travaille…"), -1.0),
    }
}

fn watch_printer(window: slint::Weak<MainWindow>, busy: std::sync::Arc<std::sync::atomic::AtomicBool>, refresh: std::sync::Arc<std::sync::atomic::AtomicBool>) {
    use std::sync::atomic::Ordering;
    std::thread::spawn(move || {
        let mut seen = None;
        loop {
            let found = drivers::detect();
            let present = found.is_some();
            let asked = refresh.swap(false, Ordering::SeqCst);
            if seen != Some(present) || asked {
                seen = Some(present);
                if let Some(model) = found {
                    drivers::set_model(model.name);
                }
                let status = if present && drivers::installed() && !busy.load(Ordering::SeqCst) { drivers::status() } else { None };
                let window = window.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(w) = window.upgrade() else { return };
                    let ui = w.global::<Ui>();
                    ui.set_printer_seen(present);
                    let (line, warning) = describe_printer(found, status.as_ref());
                    ui.set_printer_line(line.into());
                    ui.set_printer_warning(warning.into());
                    ui.set_printer_hint(if present { String::new() } else { tr("SELPHY non détectée. Branche-la en USB et allume-la : l'app la reconnaîtra toute seule.") }.into());
                    if let Some(model) = found {
                        ui.invoke_printer_found(model.name.into());
                    }
                });
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

fn describe_printer(found: Option<&drivers::Model>, status: Option<&drivers::Status>) -> (String, String) {
    let Some(model) = found else {
        return (tr("SELPHY non détectée"), String::new());
    };
    let name = model.name;
    let Some(status) = status else { return (trf("{} branchée", &[&name]), String::new()) };
    let line = state_line(name, &status.state);
    let line = match status.media.as_str() {
        "" => line,
        "P" => trf("{}, cartouche {}", &[&line, &"Postcard"]),
        media => trf("{}, cartouche {}", &[&line, &media]),
    };
    let warning = if !status.error.is_empty() && status.error != "None" {
        trf("L'imprimante signale : {}", &[&status.error])
    } else if !status.media.is_empty() && status.media != "P" {
        tr("Mets une cartouche Postcard (P) : c'est le seul format imprimé ici.")
    } else {
        String::new()
    };
    (line, warning)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Les contrôles sans fenêtre visent un modèle sans qu'il soit branché.
    if let Ok(name) = std::env::var("SELPHY_MODEL") {
        drivers::set_model(&name);
    }
    if tools::run(&args) {
        return;
    }
    let shot = tools::Shot::parse(&args);
    let remote = tools::remote_folder(&args);
    let hidden = shot.is_some() || remote.is_some();
    let mut builder = slint::winit_030::winit::event_loop::EventLoop::<slint::winit_030::SlintEvent>::with_user_event();
    if hidden {
        use slint::winit_030::winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        builder.with_activate_ignoring_other_apps(false).with_activation_policy(ActivationPolicy::Accessory);
    }
    // Un seul thème, le clair : la barre de titre ne suit jamais l'apparence du système.
    let selector = slint::BackendSelector::new().renderer_name("femtovg-wgpu".into()).with_winit_event_loop_builder(builder).with_winit_window_attributes_hook(move |a| {
        let a = a.with_theme(Some(slint::winit_030::winit::window::Theme::Light));
        if hidden { a.with_active(false) } else { a }
    });
    selector.select().expect("moteur de rendu");
    fonts::prefer_japanese();

    let window = MainWindow::new().expect("fenêtre");
    let saved = load_settings();
    drivers::set_model(&saved.printer);
    // La langue des réglages, sinon celle du système ; SELPHY_LANG=fr|en|ja pour les essais.
    let language = i18n::resolve(&std::env::var("SELPHY_LANG").unwrap_or_else(|_| saved.language.clone()));
    i18n::apply(language);
    serve_keycaps(&window);
    let ui = window.global::<Ui>();
    ui.set_language(language as i32);

    let patches = Rc::new(VecModel::from(vec![PatchCell::default(); PATCHES]));
    ui.set_patches(patches.clone().into());
    let strip = Rc::new(VecModel::<StripItem>::default());
    ui.set_strip(strip.clone().into());
    let preset_rows = Rc::new(VecModel::<MenuRow>::default());
    ui.set_presets(preset_rows.clone().into());

    let jobs = worker::start(window.as_weak(), strip.clone());
    let busy_print = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let refresh_status = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let app = Rc::new(RefCell::new(App {
        window: window.as_weak(),
        settings: saved,
        page: None,
        photos: Vec::new(),
        selected: 0,
        customs: HashMap::new(),
        print_preset: None,
        shown: None,
        welcome: true,
        calibrating: false,
        wizard: wizard::MIRE,
        colour_part: 0,
        verified: false,
        wizard_note: Said::default(),
        wizard_note_ok: false,
        finished: false,
        new_from: None,
        fine: false,
        parts_touched: [false; wizard::PARTS],
        check_passed: false,
        reading_text: Default::default(),
        reading_result: Said::default(),
        reading_bad: false,
        pending_note: Said::default(),
        preset_event: Said::default(),
        printer_skipped: false,
        view: 1,
        picked: BTreeSet::from([20]),
        anchor: 20,
        dirty: false,
        jobs,
        patches,
        strip,
        preset_rows,
        busy_print: busy_print.clone(),
        stop_batch: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        refresh_status: refresh_status.clone(),
    }));
    wire(&window, &app);
    wizard::wire(&window, &app);
    app.borrow_mut().load_readings();
    app.borrow().set_readings_text();
    app.borrow_mut().drivers_ready();
    app.borrow_mut().refresh();
    watch_printer(window.as_weak(), busy_print.clone(), refresh_status);
    if !hidden || update::feed_forced() {
        update::watch(&window, busy_print);
    }

    // Une prise de glisser-déposer : winit nomme chaque fichier à son tour, on les prend ensemble.
    let dropped = Rc::new(RefCell::new(Vec::<PathBuf>::new()));
    let taking = app.clone();
    let hovering = window.as_weak();
    let cursor = std::cell::Cell::new(slint::LogicalPosition::new(0.0, 0.0));
    window.window().on_winit_window_event(move |seen, event| {
        if let WindowEvent::CursorMoved { position, .. } = event {
            let logical = position.to_logical::<f32>(seen.scale_factor() as f64);
            cursor.set(slint::LogicalPosition::new(logical.x, logical.y));
        }
        if let Some(w) = hovering.upgrade() {
            match event {
                WindowEvent::HoveredFile(_) => w.global::<Ui>().set_drop_hover(true),
                WindowEvent::HoveredFileCancelled | WindowEvent::DroppedFile(_) => w.global::<Ui>().set_drop_hover(false),
                _ => {}
            }
        }
        if let (WindowEvent::MouseInput { state: slint::winit_030::winit::event::ElementState::Pressed, .. }, Some(w)) = (event, hovering.upgrade()) {
            let outside = w.global::<Outside>();
            outside.set_press_x(cursor.get().x);
            outside.set_press_y(cursor.get().y);
            outside.set_presses(outside.get_presses().wrapping_add(1));
        }
        if let WindowEvent::DroppedFile(path) = event {
            let first = dropped.borrow().is_empty();
            dropped.borrow_mut().push(path.clone());
            if first {
                let (dropped, taking) = (dropped.clone(), taking.clone());
                slint::Timer::single_shot(Duration::ZERO, move || {
                    let paths = std::mem::take(&mut *dropped.borrow_mut());
                    taking.borrow_mut().add(expand(paths));
                });
            }
        }
        slint::winit_030::EventResult::Propagate
    });

    let saver = app.clone();
    let save_timer = slint::Timer::default();
    save_timer.start(slint::TimerMode::Repeated, Duration::from_secs(1), move || {
        let mut app = saver.borrow_mut();
        if app.dirty {
            app.dirty = false;
            if let Ok(json) = serde_json::to_vec_pretty(&app.settings) {
                let _ = std::fs::create_dir_all(drivers::home());
                let _ = std::fs::write(settings_path(), json);
            }
        }
    });

    if let Some(shot) = shot {
        tools::drive(&window, &app, shot);
    }
    if let Some(folder) = remote {
        tools::remote(&window, &app, folder);
    }
    window.show().expect("fenêtre");
    slint::run_event_loop().expect("boucle");
    // Les derniers réglages, même modifiés moins d'une seconde avant de quitter.
    if let Ok(json) = serde_json::to_vec_pretty(&app.borrow().settings) {
        let _ = std::fs::write(settings_path(), json);
    }
    let _ = window.window().with_winit_window(|_| ());
}

fn wire(window: &MainWindow, app: &Rc<RefCell<App>>) {
    let ui = window.global::<Ui>();

    // Le choix de la langue : tout ce qu'écrit l'app se redit dans la nouvelle, et le choix est gardé.
    let a = app.clone();
    ui.on_set_language(move |chosen| {
        let language = i18n::from_index(chosen);
        i18n::apply(language);
        let mut app = a.borrow_mut();
        app.settings.language = i18n::code(language).to_string();
        app.dirty = true;
        // Les bords tapés se relisent avec le séparateur de la langue : leur valeur ne change pas.
        let (from, to) = if language == i18n::FR { ('.', ',') } else { (',', '.') };
        for text in app.reading_text.iter_mut() {
            *text = text.replace(from, &to.to_string());
        }
        app.set_readings_text();
        if let Some(w) = app.ui() {
            w.global::<Ui>().set_language(language as i32);
        }
        app.refresh_status.store(true, std::sync::atomic::Ordering::Relaxed);
        app.refresh();
    });

    let a = app.clone();
    ui.on_open(move || {
        // Sur le banc, aucune fenêtre système ne doit s'ouvrir : on y dépose les images par « drop ».
        if drivers::fake_source().is_some() {
            return;
        }
        // Le dialogue bloque la boucle : on le lance hors de l'emprunt.
        let picked = rfd::FileDialog::new().set_title(tr("Choisir des images")).pick_files();
        if let Some(paths) = picked {
            a.borrow_mut().add(expand(paths));
        }
    });
    let a = app.clone();
    ui.on_select(move |row| {
        let mut app = a.borrow_mut();
        app.selected = row as usize;
        app.clear_done();
        app.refresh();
    });
    let a = app.clone();
    ui.on_remove(move |row| {
        // La ligne porte le bouton qu'on vient de cliquer : on ne la détruit pas sous lui.
        let a = a.clone();
        slint::Timer::single_shot(Duration::ZERO, move || {
            let mut app = a.borrow_mut();
            let row = row as usize;
            if row >= app.photos.len() {
                return;
            }
            let gone = app.photos.remove(row);
            app.customs.remove(&gone);
            app.strip.remove(row);
            app.clear_done();
            if app.selected > row || (app.selected == row && row == app.photos.len() && row > 0) {
                app.selected -= 1;
            }
            app.refresh();
        });
    });
    let a = app.clone();
    ui.on_set_view_raw(move |raw| {
        let mut app = a.borrow_mut();
        app.view = if raw { 0 } else { 1 };
        app.refresh();
    });
    let a = app.clone();
    ui.on_select_preset(move |index| {
        let mut app = a.borrow_mut();
        let index = index as usize;
        if index < app.settings.presets.len() {
            app.keep_name_unique();
            app.new_from = None;
            let name = app.settings.presets[index].name.clone();
            if let Some(custom) = app.own_custom(APPLY_PRESET) {
                custom.preset = Some(name);
            } else {
                app.settings.active = index;
                if !app.settings.presets[index].locked {
                    app.settings.reference = index;
                }
            }
            app.clear_done();
            app.touched();
        }
    });
    let a = app.clone();
    ui.on_delete_preset(move |index| {
        // Le menu se ferme sur ce clic : la liste ne change pas sous lui.
        let a = a.clone();
        slint::Timer::single_shot(Duration::ZERO, move || {
            let mut app = a.borrow_mut();
            let index = index as usize;
            if !app.settings.presets.get(index).is_some_and(Preset::is_own) {
                return;
            }
            let was_active = app.settings.active == index;
            app.new_from = None;
            let gone = app.settings.presets.remove(index).name;
            if was_active {
                app.settings.active = index.min(app.settings.presets.len() - 1);
            } else if app.settings.active > index {
                app.settings.active -= 1;
            }
            app.settings = std::mem::take(&mut app.settings).normalised();
            if app.settings.reference >= index && app.settings.reference > 1 {
                app.settings.reference -= 1;
            }
            // Plus rien à régler à cet endroit de l'assistant : son écran d'état prend le relais.
            if app.calibrating && !app.settings.active_preset().is_own() {
                app.go_wizard(wizard::RECAP);
            }
            app.preset_event = if was_active {
                let now = app.settings.active_preset().clone();
                Said::new(move || trf("« {} » est supprimé, tu es sur « {} ».", &[&gone, &now.shown_name()]))
            } else {
                Said::new(move || trf("« {} » est supprimé.", &[&gone]))
            };
            app.touched();
        });
    });
    let a = app.clone();
    ui.on_dismiss_event(move || {
        let mut app = a.borrow_mut();
        app.preset_event.clear();
        app.set_words();
    });
    let a = app.clone();
    ui.on_dismiss_pending(move || {
        let mut app = a.borrow_mut();
        app.pending_note.clear();
        app.set_words();
    });
    let a = app.clone();
    ui.on_rename_preset(move |name| {
        // À la frappe : le nom ne dépend d'aucune validation. Les espaces de fin restent le temps d'écrire le mot suivant.
        let mut app = a.borrow_mut();
        let index = app.settings.active;
        // Seul un calibrage en cours de création se nomme : ensuite, son nom est imprimé sur ses mires.
        if app.new_from.is_some() && !name.trim().is_empty() && app.settings.presets[index].name != name.as_str() {
            app.settings.presets[index].name = name.to_string();
            app.wizard_note.clear();
            app.touched();
        }
    });
    let a = app.clone();
    ui.on_rename_done(move || {
        let mut app = a.borrow_mut();
        app.settle_name();
        app.refresh();
    });
    let a = app.clone();
    ui.on_set_flag(move |key, value| {
        let mut app = a.borrow_mut();
        match key.as_str() {
            "fill" => match app.own_custom(APPLY_FILL) {
                Some(custom) => custom.fill = Some(value),
                None => app.settings.fill = value,
            },
            "border-black" => match app.own_custom(APPLY_BACKGROUND) {
                Some(custom) => custom.black = Some(value),
                None => app.settings.border_black = value,
            },
            _ => {}
        }
        app.clear_done();
        app.touched();
    });
    let a = app.clone();
    ui.on_set_value(move |key, value| {
        let mut app = a.borrow_mut();
        let v = value as f64;
        // Exposition : 1/12 de diaph exact, pour retomber sur le 1/3 validé.
        match key.as_str() {
            // Le curseur remet les quatre côtés à la même valeur : le mode unifié.
            "border" => app.edit_margins(|set| {
                set.border = v;
                set.per_side = false;
            }),
            "offset-x" => app.settings.offset_x = (v * 20.0).round() / 20.0,
            "offset-y" => app.settings.offset_y = (v * 20.0).round() / 20.0,
            _ => {}
        }
        if key.as_str() == "stops" {
            // Un clic qui ne change rien ne crée pas de calibrage.
            let stops = -(v * 12.0).round() / 12.0;
            if (app.working().stops - stops).abs() > 1e-9 {
                app.editable().stops = stops;
                app.parts_touched[0] = true;
            }
        }
        app.clear_done();
        app.touched();
    });
    let a = app.clone();
    ui.on_set_margin(move |side, text| {
        let mut app = a.borrow_mut();
        let cleaned = text.trim().trim_end_matches("mm").trim().replace(',', ".").replace('−', "-");
        let Ok(value) = cleaned.parse::<f64>() else { return };
        let value = ((value * 10.0).round() / 10.0).clamp(MARGIN_RANGE.0, MARGIN_RANGE.1);
        let mut margins = app.shown_settings().margins();
        if margins[side as usize] == value {
            return;
        }
        margins[side as usize] = value;
        // Une marge tapée passe en mode par côté ; quatre valeurs égales redonnent au curseur une vraie position.
        app.edit_margins(|set| {
            set.per_side = margins.iter().any(|m| *m != value);
            set.sides = margins;
            if !set.per_side {
                set.border = value;
            }
        });
        app.clear_done();
        app.touched();
    });
    let a = app.clone();
    ui.on_set_apply(move |part, on| {
        let mut app = a.borrow_mut();
        let part = part as usize;
        if on {
            app.apply_to_all(part);
        }
        app.settings.apply_all[part] = on;
        app.clear_done();
        app.touched();
    });
    let a = app.clone();
    ui.on_set_reading(move |index, text| {
        let mut app = a.borrow_mut();
        if app.reading_text[index as usize] != text.as_str() {
            app.reading_text[index as usize] = text.to_string();
            app.set_readings_text();
            app.assess_readings();
            app.touched();
        }
    });
    let a = app.clone();
    ui.on_pick_patch(move |index, shift| {
        let mut app = a.borrow_mut();
        let index = index as usize;
        if shift {
            let (low, high) = (app.anchor.min(index), app.anchor.max(index));
            app.picked = (low..=high).collect();
        } else {
            app.picked = BTreeSet::from([index]);
            app.anchor = index;
        }
        app.refresh();
    });
    let a = app.clone();
    ui.on_set_delta(move |channel, value| {
        let mut app = a.borrow_mut();
        let channel = channel as usize;
        let anchor = app.anchor;
        let moved = value as f64 - app.working().model().drift[anchor][channel];
        // Un clic qui ne change rien ne crée pas de calibrage.
        if moved.abs() < 1e-6 {
            return;
        }
        // Une zone entraîne ses voisins ; sur une plage de la grille, tous les paliers bougent d'autant que celui qu'on suit.
        let weights = app.tune_weights();
        let part = app.colour_part as usize;
        app.parts_touched[part] = true;
        let preset = app.editable();
        for (i, weight) in weights.iter().enumerate() {
            preset.drifts[i][channel] += moved * weight;
        }
        app.touched();
    });
    let a = app.clone();
    ui.on_reset_correction(move || {
        let mut app = a.borrow_mut();
        if app.settings.active_preset().is_own() {
            app.in_place().reset();
            app.parts_touched = [false; wizard::PARTS];
            app.touched();
        }
    });
    // Une autre SELPHY branchée : sa feuille n'a pas forcément la même taille.
    let a = app.clone();
    ui.on_printer_found(move |name| {
        let mut app = a.borrow_mut();
        if app.settings.printer != name.as_str() {
            app.settings.printer = name.to_string();
            app.dirty = true;
            if drivers::installed() {
                if let Err(why) = app.load_page() {
                    if let Some(w) = app.ui() {
                        w.global::<Ui>().set_message(why.into());
                    }
                }
                app.refresh();
            }
        }
    });
    let a = app.clone();
    ui.on_dismiss_message(move || {
        if let Some(w) = a.borrow().ui() {
            w.global::<Ui>().set_message(SharedString::new());
        }
    });
    let a = app.clone();
    ui.on_install(move || {
        let Some(window) = a.borrow().ui() else { return };
        let ui = window.global::<Ui>();
        ui.set_installing(true);
        ui.set_install_error(SharedString::new());
        ui.set_install_step(tr("L'installation démarre.").into());
        ui.set_install_fraction(0.0);
        let weak = window.as_weak();
        let a = a.clone();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let progress = weak.clone();
            let outcome = drivers::install(move |k, n, label| {
                let (progress, label) = (progress.clone(), label.to_string());
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = progress.upgrade() {
                        let ui = w.global::<Ui>();
                        ui.set_install_step(format!("{label}…").into());
                        ui.set_install_fraction((k - 1) as f32 / n as f32);
                    }
                });
            });
            let _ = done_tx.send(outcome);
            let _ = slint::invoke_from_event_loop(|| {});
        });
        // La fin de l'installation repasse par le fil de l'interface, qui détient `App`.
        let poll = Rc::new(slint::Timer::default());
        let held = poll.clone();
        poll.start(slint::TimerMode::Repeated, Duration::from_millis(250), move || {
            let Ok(outcome) = done_rx.try_recv() else { return };
            held.stop();
            let mut app = a.borrow_mut();
            let Some(window) = app.ui() else { return };
            let ui = window.global::<Ui>();
            ui.set_installing(false);
            match outcome {
                Ok(()) => {
                    app.drivers_ready();
                    app.refresh_status.store(true, std::sync::atomic::Ordering::SeqCst);
                }
                Err(why) => ui.set_install_error(why.into()),
            }
        });
    });

    let a = app.clone();
    ui.on_print(move || {
        let app = a.borrow();
        if let Some(item) = app.current() {
            start_print(&app, vec![(item, app.shown_settings(), app.printed_preset())]);
        }
    });
    let a = app.clone();
    ui.on_print_all(move || {
        let app = a.borrow();
        start_print(&app, app.photos.iter().map(|p| app.photo_job(p)).collect());
    });
    let a = app.clone();
    ui.on_stop_batch(move || {
        let app = a.borrow();
        app.stop_batch.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(w) = app.ui() {
            w.global::<Ui>().set_batch_stopping(true);
        }
    });
}

/// Imprime les feuilles l'une après l'autre, chacune attendant que la précédente soit sortie. Une erreur ou un arrêt laisse les suivantes.
fn start_print(app: &App, items: Vec<(Item, Settings, Preset)>) {
    use std::sync::atomic::Ordering;
    let (Some(page), Some(window)) = (app.page.clone(), app.ui()) else { return };
    let total = items.len();
    if total == 0 {
        return;
    }
    let ui = window.global::<Ui>();
    ui.set_printing(true);
    ui.set_print_done(false);
    ui.set_message(SharedString::new());
    ui.set_print_step(tr("Préparation de la feuille…").into());
    ui.set_print_fraction(-1.0);
    ui.set_batching(total > 1);
    ui.set_batch_stopping(false);
    app.stop_batch.store(false, Ordering::SeqCst);
    app.busy_print.store(true, Ordering::SeqCst);
    let (weak, busy, refresh, stop) = (window.as_weak(), app.busy_print.clone(), app.refresh_status.clone(), app.stop_batch.clone());
    std::thread::spawn(move || {
        let mut done = 0;
        let mut failure = None;
        for (k, (item, settings, printed)) in items.iter().enumerate() {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            let steps = weak.clone();
            let result = worker::print(item, settings, printed, &page, move |state| {
                let (words, fraction) = print_words(state);
                let words = if total > 1 { trf("Photo {} sur {} : {}", &[&(k + 1), &total, &words.to_lowercase()]) } else { words };
                let steps = steps.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = steps.upgrade() {
                        let ui = w.global::<Ui>();
                        ui.set_print_step(words.into());
                        ui.set_print_fraction(fraction);
                    }
                });
            });
            match result {
                Ok(()) => done += 1,
                Err(why) => {
                    failure = Some(why);
                    break;
                }
            }
        }
        busy.store(false, Ordering::SeqCst);
        refresh.store(true, Ordering::SeqCst);
        let _ = slint::invoke_from_event_loop(move || {
            let Some(w) = weak.upgrade() else { return };
            let ui = w.global::<Ui>();
            ui.set_printing(false);
            ui.set_batching(false);
            ui.set_batch_done(total > 1);
            if let Some(why) = failure {
                ui.set_message(
                    if total > 1 {
                        trf("{} sur {} sont sorties. Le tirage n'est pas sorti : {} Vérifie que l'imprimante est allumée, le papier et la cartouche en place, puis relance.", &[&done, &total, &why])
                    } else {
                        trf("Le tirage n'est pas sorti : {} Vérifie que l'imprimante est allumée, le papier et la cartouche en place, puis relance.", &[&why])
                    }
                    .into(),
                );
                return;
            }
            LAST_PRINT.set(Some((done, total)));
            ui.set_done_line(done_words(done, total).into());
            ui.invoke_print_finished();
        });
    });
}
