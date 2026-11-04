//! Le fil des images : décode, compose, applique la courbe, et rend la dernière demande seulement.

use std::collections::{HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

use slint::{ComponentHandle, Image, Model, VecModel};

use crate::engine::{self, Page, Preset, Rgb, Settings};
use crate::i18n::tr;
use crate::{MainWindow, StripItem, Ui, drivers, i18n, loader, mire, slint_image};

/// Le grand côté gardé pour l'aperçu, assez pour une feuille de 300 dpi sans décoder 35 Mpx à chaque réglage.
const PROXY_LONGEST: usize = 2400;
const THUMB_LONGEST: usize = 240;
/// Les photos gardées décodées, 14 Mo chacune : passer de l'une à l'autre ne redécode rien.
const PROXIES_KEPT: usize = 12;
/// Les décodages de fond simultanés, pour ce qui est déjà sur le disque. Ce qui vient d'iCloud passe un par un :
/// mesuré sur quatre scans, en parallèle le débit tombe de 8 à 3 Mo/s et l'aperçu met 45 s.
const BACKGROUND_DECODERS: usize = 3;
/// Le cache disque des aperçus : macOS réexpulse vite les fichiers iCloud quand le disque est plein.
const CACHE_BYTES: u64 = 400 << 20;
const CACHE_QUALITY: f64 = 0.92;
/// Ce qui dépasse du papier s'efface vers le fond de la vue.
const OUTSIDE_PAPER: f32 = 0.78;
/// `palette-canvas` de `ui/ds/tokens.slint` : le débord se fond vers le fond clair de la vue.
const CANVAS_LEVEL: f32 = 236.0;
/// Le filet autour du papier, juste hors de lui : un papier blanc se détache peu du fond. Affichage seulement.
const PAPER_LINE: u8 = 186;
const PAPER_LINE_PX: f64 = 3.0;
/// `palette-accent` de `ui/ds/tokens.slint`, pour la ligne de comparaison.

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Corrected,
    Raw,
}

#[derive(Clone, PartialEq)]
pub enum Item {
    /// Son décalage, en mm : nul au temps 1, celui des réglages à la vérification. Et le nom du calibrage, imprimé pour la retrouver.
    Mire((f64, f64), String),
    Photo(PathBuf),
}

pub enum Job {
    /// `printed` est le preset du tirage, `printer` celui qui simule l'imprimante.
    Preview { item: Item, settings: Settings, printed: Preset, printer: Preset, mode: Mode, page: Page },
    Thumb { path: PathBuf },
}

#[derive(Default)]
struct ProxyState {
    /// Du plus ancien au plus récemment servi.
    kept: VecDeque<(PathBuf, Arc<Rgb>)>,
    loading: HashSet<PathBuf>,
    /// Les aperçus demandés et pas encore servis : le fond leur cède la place.
    awaited: usize,
}

/// Les photos décodées, partagées entre l'aperçu et les décodages de fond : jamais deux fois la même en parallèle.
#[derive(Default)]
struct Proxies {
    state: Mutex<ProxyState>,
    arrived: Condvar,
    /// Un seul téléchargement de fond à la fois.
    download: Mutex<()>,
}

/// Où se range l'aperçu d'un fichier ; sa taille et sa date en font partie, un fichier modifié repart de zéro.
fn cache_file(path: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(path).ok()?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (path, meta.len(), meta.modified().ok()).hash(&mut hasher);
    Some(drivers::home().join("cache").join(format!("{:016x}.jpg", hasher.finish())))
}

pub fn is_cached(path: &Path) -> bool {
    cache_file(path).is_some_and(|file| file.exists())
}

fn read_cache(path: &Path) -> Option<Rgb> {
    let file = cache_file(path)?;
    let proxy = loader::load(&file, None).ok()?;
    // Sa date dit quand il a servi : c'est elle qui protège les plus utiles quand on fait de la place.
    if let Ok(handle) = std::fs::File::options().write(true).open(&file) {
        let _ = handle.set_modified(std::time::SystemTime::now());
    }
    Some(proxy)
}

fn write_cache(path: &Path, proxy: &Rgb) {
    let Some(file) = cache_file(path) else { return };
    let Some(folder) = file.parent() else { return };
    if std::fs::create_dir_all(folder).is_err() || loader::save_jpeg(proxy, &file, CACHE_QUALITY).is_err() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    let mut files: Vec<_> = entries.flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.metadata().ok()?.len(), e.path()))).collect();
    files.sort();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    for (_, size, old) in files {
        if total <= CACHE_BYTES {
            break;
        }
        if std::fs::remove_file(old).is_ok() {
            total -= size;
        }
    }
}

impl Proxies {
    fn get(&self, path: &Path) -> Result<Arc<Rgb>, String> {
        let mut state = self.state.lock().expect("photos");
        loop {
            if let Some(at) = state.kept.iter().position(|(p, _)| p == path) {
                let entry = state.kept.remove(at).expect("présente");
                let proxy = entry.1.clone();
                state.kept.push_back(entry);
                return Ok(proxy);
            }
            if !state.loading.contains(path) {
                break;
            }
            state = self.arrived.wait(state).expect("photos");
        }
        state.loading.insert(path.to_path_buf());
        drop(state);
        let loaded = match read_cache(path) {
            Some(proxy) => Ok(Arc::new(proxy)),
            None => loader::load(path, Some(PROXY_LONGEST)).map(|proxy| {
                write_cache(path, &proxy);
                Arc::new(proxy)
            }),
        };
        let mut state = self.state.lock().expect("photos");
        state.loading.remove(path);
        if let Ok(proxy) = &loaded {
            state.kept.push_back((path.to_path_buf(), proxy.clone()));
            if state.kept.len() > PROXIES_KEPT {
                state.kept.pop_front();
            }
        }
        self.arrived.notify_all();
        loaded
    }
}

impl Proxies {
    fn await_preview(&self) {
        self.state.lock().expect("photos").awaited += 1;
    }

    fn preview_served(&self) {
        self.state.lock().expect("photos").awaited -= 1;
        self.arrived.notify_all();
    }

    /// Le fond : il cède à l'aperçu, et ne prend qu'un téléchargement à la fois.
    fn get_in_background(&self, path: &Path) -> Result<Arc<Rgb>, String> {
        let mut state = self.state.lock().expect("photos");
        while state.awaited > 0 {
            state = self.arrived.wait(state).expect("photos");
        }
        drop(state);
        if loader::is_dataless(path) && !is_cached(path) {
            let _turn = self.download.lock().expect("téléchargement");
            let mut state = self.state.lock().expect("photos");
            while state.awaited > 0 {
                state = self.arrived.wait(state).expect("photos");
            }
            drop(state);
            return self.get(path);
        }
        self.get(path)
    }
}

fn thumbnail(proxy: &Rgb) -> Result<Rgb, String> {
    let ratio = THUMB_LONGEST as f64 / proxy.width.max(proxy.height) as f64;
    let (w, h) = ((proxy.width as f64 * ratio).round().max(1.0) as usize, (proxy.height as f64 * ratio).round().max(1.0) as usize);
    proxy.resized(w, h, (0.0, 0.0, proxy.width as f64, proxy.height as f64))
}

pub fn mire_caption(printed: &Preset) -> String {
    if printed.locked { tr("Mire sans correction") } else { tr("Mire corrigée") }
}

pub fn start(window: slint::Weak<MainWindow>, strip: Rc<VecModel<StripItem>>) -> Sender<Job> {
    let (tx, rx) = channel::<Job>();
    // Le modèle de la bande vit sur le fil de l'interface ; on y repasse par la boucle d'événements.
    thread_local! { static STRIP: std::cell::RefCell<Option<Rc<VecModel<StripItem>>>> = const { std::cell::RefCell::new(None) }; }
    STRIP.with(|s| *s.borrow_mut() = Some(strip));
    let proxies = Arc::new(Proxies::default());
    // Les décodages de fond : la vignette sort de la même lecture, et la photo est prête quand on la choisit.
    let (background, waiting) = channel::<PathBuf>();
    let waiting = Arc::new(Mutex::new(waiting));
    for _ in 0..BACKGROUND_DECODERS {
        let (proxies, waiting) = (proxies.clone(), waiting.clone());
        std::thread::spawn(move || {
            loop {
                let next = waiting.lock().expect("file").recv();
                let Ok(path) = next else { return };
                let Some(thumb) = proxies.get_in_background(&path).ok().and_then(|proxy| thumbnail(&proxy).ok()) else { continue };
                let _ = slint::invoke_from_event_loop(move || {
                    let image = slint_image(&thumb);
                    let shown = path.to_string_lossy();
                    STRIP.with(|s| {
                        if let Some(strip) = s.borrow().as_ref()
                            && let Some(row) = strip.iter().position(|item| item.path == shown.as_ref())
                            && let Some(mut item) = strip.row_data(row)
                        {
                            item.thumb = image;
                            strip.set_row_data(row, item);
                        }
                    });
                });
            }
        });
    }
    std::thread::spawn(move || run(rx, window, proxies, background));
    tx
}

/// La feuille avant courbe, déjà remise droite pour l'écran, et ce qui l'a produite.
struct Composed {
    key: String,
    display: Rgb,
    rotated: bool,
}

fn run(rx: Receiver<Job>, window: slint::Weak<MainWindow>, proxies: Arc<Proxies>, background: Sender<PathBuf>) {
    let mut composed: Option<Composed> = None;
    while let Ok(first) = rx.recv() {
        // Seul le dernier aperçu demandé compte ; il passe devant tout le reste, et le fond l'apprend avant de démarrer.
        let mut preview = None;
        let mut thumbs = Vec::new();
        for job in std::iter::once(first).chain(rx.try_iter()) {
            match job {
                Job::Preview { .. } => preview = Some(job),
                Job::Thumb { path } => thumbs.push(path),
            }
        }
        let waited = preview.is_some();
        if waited {
            proxies.await_preview();
        }
        for path in thumbs {
            let _ = background.send(path);
        }
        let Some(Job::Preview { item, settings, printed, printer, mode, page }) = preview else { continue };
        let result = prepare(&item, &settings, &printed, &page, &proxies, &mut composed).map(|c| (render(c, &settings, &printer, mode, &page), paper_rect(&settings, &page, c.rotated), c.rotated));
        if waited {
            proxies.preview_served();
        }
        let weak = window.clone();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(w) = weak.upgrade() else { return };
            let ui = w.global::<Ui>();
            ui.set_loading(false);
            match result {
                Ok((rgb, (left, top, right, bottom), rotated)) => {
                    // Le bord du papier en fractions de l'image, pour y faire pointer les bulles des marges.
                    let (w, h) = (rgb.width as f64, rgb.height as f64);
                    ui.set_paper_left((left / w) as f32);
                    ui.set_paper_top((top / h) as f32);
                    ui.set_paper_right((right / w) as f32);
                    ui.set_paper_bottom((bottom / h) as f32);
                    ui.set_preview(slint_image(&rgb));
                    ui.set_sheet_turned(rotated);
                }
                Err(why) => {
                    ui.set_preview(Image::default());
                    ui.set_message(why.into());
                }
            }
        });
    }
}

fn prepare<'a>(item: &Item, settings: &Settings, printed: &Preset, page: &Page, proxies: &Proxies, composed: &'a mut Option<Composed>) -> Result<&'a Composed, String> {
    let key = match item {
        // La langue en fait partie : la mire porte des mots.
        Item::Mire(offset, name) => format!("mire|{}|{}|{name}|{}|{offset:?}", i18n::current(), page.width_px, mire_caption(printed)),
        Item::Photo(path) => format!("{}|{}|{}|{:?}|{}|{}|{}", page.width_px, path.display(), settings.fill, settings.margins(), settings.border_black, settings.offset_x, settings.offset_y),
    };
    if composed.as_ref().is_none_or(|c| c.key != key) {
        let (sheet, rotated) = match item {
            Item::Mire(offset, name) => (mire::draw(page, name, &mire_caption(printed), *offset), false),
            Item::Photo(path) => engine::compose(&*proxies.get(path)?, page, settings)?,
        };
        let display = if rotated { sheet.rotate_cw() } else { sheet };
        *composed = Some(Composed { key, display, rotated });
    }
    Ok(composed.as_ref().expect("composée"))
}

/// Le papier en pixels de l'image affichée, tourné comme elle : (x, y) devient (H − y, x).
fn paper_rect(settings: &Settings, page: &Page, rotated: bool) -> (f64, f64, f64, f64) {
    let (px, py) = settings.paper_offset();
    let (sheet_w, sheet_h) = (page.width_px as f64, page.height_px as f64);
    let (nw, nh) = (page.mm(page.nominal_mm.0), page.mm(page.nominal_mm.1));
    let x0 = (sheet_w - nw) / 2.0 + page.mm(px);
    let y0 = (sheet_h - nh) / 2.0 + page.mm(py);
    if rotated { (sheet_h - y0 - nh, x0, sheet_h - y0, x0 + nw) } else { (x0, y0, x0 + nw, y0 + nh) }
}

/// Ce qui sortira sur le papier. Corrigée, l'image arrive telle quelle ; sans correction, elle passe par
/// l'écart de l'imprimante. Ce qui dépasse du papier s'efface, le papier étant là où la mire l'a mesuré.
fn render(composed: &Composed, settings: &Settings, printer: &Preset, mode: Mode, page: &Page) -> Rgb {
    let lut = printer.model().printer;
    let paper = engine::paper_lut();
    let mut out = composed.display.clone();
    let (w, h) = (out.width, out.height);
    let (left, top, right, bottom) = paper_rect(settings, page, composed.rotated);
    let inside_x = |x: usize| (x as f64) >= left && (x as f64) < right;
    let inside_y = |y: usize| (y as f64) >= top && (y as f64) < bottom;
    let on_line = |x: usize, y: usize| {
        let (x, y) = (x as f64, y as f64);
        x >= left - PAPER_LINE_PX && x < right + PAPER_LINE_PX && y >= top - PAPER_LINE_PX && y < bottom + PAPER_LINE_PX
    };
    for y in 0..h {
        for x in 0..w {
            let at = (y * w + x) * 3;
            let pixel = &mut out.px[at..at + 3];
            if mode == Mode::Raw {
                pixel[0] = lut[0][pixel[0] as usize];
                pixel[1] = lut[1][pixel[1] as usize];
                pixel[2] = lut[2][pixel[2] as usize];
            }
            if inside_x(x) && inside_y(y) {
                for value in pixel.iter_mut() {
                    *value = paper[*value as usize];
                }
            } else {
                if on_line(x, y) {
                    pixel.fill(PAPER_LINE);
                    continue;
                }
                for value in pixel.iter_mut() {
                    *value = (*value as f32 + (CANVAS_LEVEL - *value as f32) * OUTSIDE_PAPER) as u8;
                }
            }
        }
    }
    out
}

/// La feuille à imprimer : photo décodée en entier, composée, passée par la courbe.
pub fn final_sheet(item: &Item, settings: &Settings, printed: &Preset, page: &Page) -> Result<Rgb, String> {
    let sheet = match item {
        Item::Mire(offset, name) => mire::draw(page, name, &mire_caption(printed), *offset),
        Item::Photo(path) => engine::compose(&loader::load(path, None)?, page, settings)?.0,
    };
    Ok(sheet.apply_lut(&printed.lut()))
}

pub fn print(item: &Item, settings: &Settings, printed: &Preset, page: &Page, mut state: impl FnMut(&str)) -> Result<(), String> {
    let sheet = final_sheet(item, settings, printed, page)?;
    if drivers::fake_source().is_some() {
        return fake_print(&sheet, settings, page, state);
    }
    state("Génération du spool");
    let spool = drivers::render_spool(&sheet, page)?;
    drivers::send_spool(&spool, state)
}

/// `SELPHY_FAKE_PRINTER=autre` : une imprimante qui n'est pas celle du réglage type, 0,5 diaph trop sombre,
/// clairs jaunes, moyens magenta, noirs bleus, et d'autres bords. Le papier ne ressemble donc pas à l'écran d'emblée.
fn fake_printer() -> (Preset, [f64; 4]) {
    if std::env::var("SELPHY_FAKE_PRINTER").as_deref() != Ok("autre") {
        return (Preset::validated(), engine::MEASURED_READINGS);
    }
    let bump = |index: usize, centre: f64, reach: f64| (1.0 - (index as f64 * 5.0 - centre).abs() / reach).max(0.0);
    let mut truth = Preset { name: "Autre imprimante".into(), locked: false, stops: 0.5, factory: false, starter: false, drifts: [[0.0; 3]; engine::PATCHES] };
    for (index, drift) in truth.drifts.iter_mut().enumerate() {
        // Le blanc reste celui du papier : la teinte des clairs s'éteint à 0.
        drift[2] -= 16.0 * bump(index, 15.0, 25.0).min(index as f64 / 3.0);
        drift[1] -= 13.0 * bump(index, 50.0, 30.0);
        drift[2] += 14.0 * bump(index, 100.0, 30.0);
    }
    (truth, [-1.0, 1.0, 0.5, -0.5])
}

/// Le banc de test : la feuille passe par une imprimante au défaut connu, et sort en photo, coupée au papier réel.
fn fake_print(sheet: &Rgb, _settings: &Settings, page: &Page, mut state: impl FnMut(&str)) -> Result<(), String> {
    for step in ["Sending spool data", "Printing YELLOW", "Printing MAGENTA", "Printing CYAN", "Printing LAMINATE"] {
        state(step);
        std::thread::sleep(std::time::Duration::from_millis(600));
    }
    let (truth, readings) = fake_printer();
    let out = sheet.apply_lut(&truth.model().printer);
    let [g, d, h, b] = readings;
    let (px, py) = ((g - d) / 2.0, (h - b) / 2.0);
    let (nw, nh) = (page.mm(page.nominal_mm.0), page.mm(page.nominal_mm.1));
    let x0 = ((page.width_px as f64 - nw) / 2.0 + page.mm(px)).round() as usize;
    let y0 = ((page.height_px as f64 - nh) / 2.0 + page.mm(py)).round() as usize;
    let (w, h) = (nw.round() as usize, nh.round() as usize);
    let mut paper = Rgb::filled(w, h, 255);
    for row in 0..h {
        let from = ((y0 + row) * out.width + x0) * 3;
        let to = row * w * 3;
        paper.px[to..to + w * 3].copy_from_slice(&out.px[from..from + w * 3]);
    }
    let folder = drivers::home().join("papier");
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let number = std::fs::read_dir(&folder).map_or(0, |d| d.count()) + 1;
    crate::tools::write_png(&folder.join(format!("tirage_{number}.png")).to_string_lossy(), w as u32, h as u32, false, &paper.px);
    Ok(())
}
