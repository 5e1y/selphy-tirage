//! Les entrées de contrôle, sans impression : `--lut`, `--spool`, `--mire`, et `--shot`, la fenêtre rendue invisible.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use slint::ComponentHandle;
use slint::winit_030::WinitWindowAccessor;

use crate::engine::{Preset, Settings};
use crate::worker::{self, Item};
use crate::{App, MainWindow, Ui, drivers, engine, mire};

/// Le décalage que `selphy_prep.py` applique : `--spool` le rejoue pour rester comparable au Python, quel que soit le défaut d'un `Settings` neuf.
const PYTHON_OFFSET: (f64, f64) = (-0.5, -0.9);

pub fn write_png(path: &str, width: u32, height: u32, rgba: bool, data: &[u8]) {
    let file = std::fs::File::create(path).expect("png");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(if rgba { png::ColorType::Rgba } else { png::ColorType::Rgb });
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().expect("png").write_image_data(data).expect("png");
}

/// Vrai si une commande de contrôle a été servie.
pub fn run(args: &[String]) -> bool {
    match args.first().map(String::as_str) {
        Some("--lut") => {
            let lut = Preset::validated().lut();
            println!("{}", serde_json::to_string(&lut.map(|c| c.to_vec())).expect("json"));
            true
        }
        Some("--boxes") => {
            let page = drivers::page().expect("PPD");
            for margin in [5.0, 0.0, -2.0, -6.0] {
                println!("marge {margin:>4} : sans décalage {:?}, décalé {:?}", engine::photo_box(&page, [margin; 4], false, (0.0, 0.0)), engine::photo_box(&page, [margin; 4], false, PYTHON_OFFSET));
            }
            println!("page {}x{}, bord fini à {:.1} et {:.1} px", page.width_px, page.height_px, (page.width_px as f64 - page.mm(page.nominal_mm.0)) / 2.0, (page.height_px as f64 - page.mm(page.nominal_mm.1)) / 2.0);
            true
        }
        // La compensation et l'écart se défont-ils bien ? Écart maximal sur l'image, avec et sans retouche.
        Some("--check") => {
            let mut touched = Preset::validated();
            touched.drifts[15] = [4.0, 0.0, -3.0];
            touched.drifts[3] = [-2.0, 1.5, 0.0];
            for (name, settings) in [("validé", Preset::validated()), ("retouché", touched), ("sans correction", Preset::none())] {
                let model = settings.model();
                let mut worst = 0.0f64;
                for c in 0..3 {
                    for v in 12..=250 {
                        worst = worst.max((model.apparent[c][model.correction[c][v] as usize] - v as f64).abs());
                    }
                }
                println!("{name} : aller-retour, écart max {worst:.2} ; noir {:?} ; dérive noir {:?}", [model.printer[0][0], model.printer[1][0], model.printer[2][0]], model.drift[20]);
            }
            true
        }
        // --spool ENTRÉE SORTIE [--raw] [--no-offset] : même sortie que selphy_prep.py, sans imprimer.
        Some("--spool") => {
            let (input, output) = (PathBuf::from(&args[1]), &args[2]);
            let mut settings = Settings { offset_x: PYTHON_OFFSET.0, offset_y: PYTHON_OFFSET.1, ..Settings::default() };
            let printed = if args.iter().any(|a| a == "--raw") { Preset::none() } else { Preset::validated() };
            if args.iter().any(|a| a == "--no-offset") {
                settings.offset_x = 0.0;
                settings.offset_y = 0.0;
            }
            let page = drivers::page().expect("PPD");
            // --sheet : l'entrée est déjà une feuille, la composition ne s'en mêle pas.
            let sheet = if args.iter().any(|a| a == "--sheet") {
                crate::loader::load(&input, None).expect("feuille").apply_lut(&printed.lut())
            } else {
                worker::final_sheet(&Item::Photo(input), &settings, &printed, &page).expect("feuille")
            };
            std::fs::write(output, drivers::render_spool(&sheet, &page).expect("spool")).expect("écriture");
            true
        }
        Some("--mire") => {
            let page = drivers::page().expect("PPD");
            // --mire SORTIE [DX DY] : le décalage en mm, celui de la mire de vérification.
            let shift = |at: usize| args.get(at).and_then(|v| v.parse().ok()).unwrap_or(0.0);
            let printed = if args.len() > 2 { Preset::validated() } else { Preset::none() };
            let sheet = mire::draw(&page, &printed.name, &worker::mire_caption(&printed), (shift(2), shift(3)));
            write_png(&args[1], sheet.width as u32, sheet.height as u32, false, &sheet.px);
            true
        }
        // Lance l'installateur dans SELPHY_HOME, sans passer par la fenêtre.
        Some("--install") => {
            match drivers::install(|k, n, label| eprintln!("{k}/{n} {label}")) {
                drivers::Installed::Done => eprintln!("installé : {}", drivers::home().display()),
                drivers::Installed::NeedsAppleTools => eprintln!("outils Apple absents"),
                drivers::Installed::Failed(why) => eprintln!("{why}"),
            }
            true
        }
        // Chronomètre le chargement d'une image, étape par étape.
        Some("--time") => {
            let path = PathBuf::from(&args[1]);
            let page = drivers::page().expect("PPD");
            let settings = Settings::default();
            let clock = std::time::Instant::now();
            let lap = |name: &str, last: &mut std::time::Duration| {
                let now = clock.elapsed();
                eprintln!("{name:<14}{:>7.0} ms", (now - *last).as_secs_f64() * 1000.0);
                *last = now;
            };
            let mut last = std::time::Duration::ZERO;
            let _ = crate::loader::load(&path, Some(240)).expect("vignette");
            lap("vignette 240", &mut last);
            let proxy = crate::loader::load(&path, Some(2400)).expect("proxy");
            lap("proxy 2400", &mut last);
            let (sheet, rotated) = engine::compose(&proxy, &page, &settings).expect("compose");
            lap("composition", &mut last);
            let display = if rotated { sheet.rotate_cw() } else { sheet };
            lap("rotation", &mut last);
            let _ = display.apply_lut(&Preset::validated().model().printer);
            lap("courbe", &mut last);
            let _ = crate::loader::load(&path, None).expect("pleine");
            lap("pleine taille", &mut last);
            true
        }
        Some("--page") => {
            println!("{:?} bleed {:?}", drivers::page().expect("PPD"), drivers::page().expect("PPD").bleed_mm());
            let _ = engine::PATCHES;
            true
        }
        _ => false,
    }
}

pub struct Shot {
    output: String,
    screen: String,
    photos: Vec<PathBuf>,
}

impl Shot {
    /// --shot SORTIE.png home|calib|print|raw|menu|remove|click-remove|cold|none-edit [IMAGES…]
    pub fn parse(args: &[String]) -> Option<Shot> {
        if args.first().map(String::as_str) != Some("--shot") {
            return None;
        }
        Some(Shot { output: args[1].clone(), screen: args[2].clone(), photos: args[3..].iter().map(PathBuf::from).collect() })
    }
}

fn hide(window: &MainWindow) {
    use objc2::runtime::AnyObject;
    use objc2::{msg_send, rc::Retained};
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let _ = window.window().with_winit_window(|w| {
        let handle = w.window_handle().ok()?;
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else { return None };
        let view: *mut AnyObject = handle.ns_view.as_ptr().cast();
        // SAFETY: la NSView vivante de winit, sur le fil principal.
        unsafe {
            let ns_window: Option<Retained<AnyObject>> = msg_send![view, window];
            let ns_window = ns_window?;
            let _: () = msg_send![&*ns_window, setAlphaValue: 0.0f64];
            let _: () = msg_send![&*ns_window, setIgnoresMouseEvents: true];
        }
        Some(())
    });
}

/// Monte l'écran demandé, attend l'aperçu, écrit la capture et quitte. La fenêtre reste invisible.
pub fn drive(window: &MainWindow, app: &Rc<RefCell<App>>, shot: Shot) {
    {
        let mut app = app.borrow_mut();
        // La bienvenue est l'écran `home` : les autres vont droit à leur étape.
        if shot.screen != "home" {
            app.settings.onboarded = true;
            app.welcome = false;
            window.global::<Ui>().set_home(false);
        }
        if shot.screen == "calib" || shot.screen == "none-edit" {
            app.go_wizard(crate::wizard::COLOURS);
            app.set_colour_part(1);
        }
        if ["print", "raw", "menu", "click-remove", "cold"].contains(&shot.screen.as_str()) {
            app.add(shot.photos.clone());
        }
        if shot.screen == "raw" {
            app.view = 0;
        }
        app.refresh();
    }
    // Conduit l'écran par ses vrais rappels, ceux que la main déclenche.
    if shot.screen == "remove" {
        let ui = window.global::<Ui>();
        app.borrow_mut().add(shot.photos.clone());
        ui.invoke_select(1);
        ui.invoke_remove(1);
        let held = app.clone();
        slint::Timer::single_shot(Duration::from_millis(50), move || {
            let app = held.borrow();
            let names: Vec<_> = app.photos.iter().filter_map(|p| p.file_name()).collect();
            eprintln!("après suppression : {names:?}, choisie {}, lignes {}", app.selected, slint::Model::row_count(&*app.strip));
        });
    }
    if shot.screen == "none-edit" {
        let ui = window.global::<Ui>();
        ui.invoke_select_preset(0);
        ui.invoke_set_value("border".into(), -2.0);
        ui.invoke_pick_patch(15, false);
        ui.invoke_pick_patch(19, true);
        ui.invoke_set_delta(0, 10.0);
        eprintln!("presets : {:?}, actif {}", app.borrow().settings.presets.iter().map(|p| p.name.clone()).collect::<Vec<_>>(), app.borrow().settings.active);
    }
    window.window().set_size(slint::LogicalSize::new(1280.0, 820.0));
    let hidden = window.as_weak();
    slint::Timer::single_shot(Duration::ZERO, move || {
        if let Some(w) = hidden.upgrade() {
            hide(&w);
        }
    });
    let weak = window.as_weak();
    let probe = Rc::downgrade(app);
    let tick = Rc::new(slint::Timer::default());
    let held = tick.clone();
    let count = std::cell::Cell::new(0);
    let started = std::time::Instant::now();
    let told = std::cell::Cell::new(false);
    tick.start(slint::TimerMode::Repeated, Duration::from_millis(50), move || {
        let Some(w) = weak.upgrade() else { return };
        hide(&w);
        w.window().request_redraw();
        count.set(count.get() + 1);
        // De vrais clics, dans la fenêtre invisible, aux places qu'une main viserait.
        let click = |x: f32, y: f32| {
            use slint::platform::{PointerEventButton, WindowEvent};
            let position = slint::LogicalPosition::new(x, y);
            let window = w.window();
            window.dispatch_event(WindowEvent::PointerMoved { position });
            window.dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
            window.dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
        };
        match (shot.screen.as_str(), count.get()) {
            ("menu", 30) => click(1100.0, 195.0),
            ("click-remove", 30) => w.window().dispatch_event(slint::platform::WindowEvent::PointerMoved { position: slint::LogicalPosition::new(60.0, 768.0) }),
            ("click-remove", 34) => click(93.0, 744.0),
            _ => {}
        }
        if !told.get() && !w.global::<Ui>().get_loading() && w.global::<Ui>().get_preview().size().width > 0 {
            told.set(true);
            eprintln!("aperçu là en {:.0} ms", started.elapsed().as_secs_f64() * 1000.0);
        }
        // Attend que l'aperçu soit là ; une photo sur iCloud peut mettre plusieurs secondes à arriver.
        let thumbs_pending = shot.screen == "cold" && slint::Model::iter(&w.global::<Ui>().get_strip()).any(|item| item.thumb.size().width == 0);
        if count.get() < 60 || ((w.global::<Ui>().get_loading() || thumbs_pending) && count.get() < 4800) {
            return;
        }
        if shot.screen == "cold" {
            eprintln!("toutes les vignettes en {:.0} ms", started.elapsed().as_secs_f64() * 1000.0);
        }
        held.stop();
        if let Some(app) = probe.upgrade() {
            let app = app.borrow();
            let names: Vec<_> = app.photos.iter().filter_map(|p| p.file_name()).collect();
            eprintln!("images {names:?}, choisie {}", app.selected);
        }
        match w.window().take_snapshot() {
            Ok(shot_image) => {
                let bytes: &[u8] = shot_image.as_bytes();
                write_png(&shot.output, shot_image.width(), shot_image.height(), true, bytes);
                eprintln!("capture : {}x{}", shot_image.width(), shot_image.height());
            }
            Err(e) => eprintln!("capture impossible : {e}"),
        }
        let _ = slint::quit_event_loop();
    });
}

/// `--remote DOSSIER` : la fenêtre reste invisible et obéit à des commandes déposées dans DOSSIER/cmd.
/// Chaque ligne : click X Y | move X Y | drag X0 Y0 X1 Y1 | wheel X Y DY | type TEXTE | key return|tab|escape|backspace
/// | drop CHEMIN | shot CHEMIN | size L H | quit. La réponse arrive dans DOSSIER/out.
pub fn remote_folder(args: &[String]) -> Option<PathBuf> {
    (args.first().map(String::as_str) == Some("--remote")).then(|| PathBuf::from(&args[1]))
}

pub fn remote(window: &MainWindow, app: &Rc<RefCell<App>>, folder: PathBuf) {
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    window.window().set_size(slint::LogicalSize::new(1280.0, 820.0));
    let (weak, held_app) = (window.as_weak(), app.clone());
    let tick = Rc::new(slint::Timer::default());
    let held = tick.clone();
    tick.start(slint::TimerMode::Repeated, Duration::from_millis(40), move || {
        let _ = &held;
        let Some(w) = weak.upgrade() else { return };
        hide(&w);
        let cmd = folder.join("cmd");
        let Ok(text) = std::fs::read_to_string(&cmd) else { return };
        let _ = std::fs::remove_file(&cmd);
        let window = w.window();
        let at = |x: &str, y: &str| slint::LogicalPosition::new(x.parse().unwrap_or(0.0), y.parse().unwrap_or(0.0));
        let press = |key: slint::SharedString| {
            window.dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
            window.dispatch_event(WindowEvent::KeyReleased { text: key });
        };
        // Comme le crochet de la vraie fenêtre : chaque appui est compté avant d'être reçu.
        let pressed = |position: slint::LogicalPosition| {
            let outside = w.global::<crate::Outside>();
            outside.set_press_x(position.x);
            outside.set_press_y(position.y);
            outside.set_presses(outside.get_presses().wrapping_add(1));
        };
        let mut reply = String::from("ok");
        let line = text.trim();
        let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
        let parts: Vec<&str> = rest.split_whitespace().collect();
        match (verb, parts.as_slice()) {
            ("click", [x, y]) => {
                let position = at(x, y);
                window.dispatch_event(WindowEvent::PointerMoved { position });
                pressed(position);
                window.dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
                window.dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
            }
            // L'appui et le relâchement séparés, comme une vraie souris : entre les deux, la boucle fait tourner ses `changed`.
            ("down", [x, y]) => {
                let position = at(x, y);
                pressed(position);
                window.dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
            }
            ("up", [x, y]) => window.dispatch_event(WindowEvent::PointerReleased { position: at(x, y), button: PointerEventButton::Left }),
            ("dblclick", [x, y]) => {
                let position = at(x, y);
                window.dispatch_event(WindowEvent::PointerMoved { position });
                pressed(position);
                for _ in 0..2 {
                    window.dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
                    window.dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
                }
            }
            ("move", [x, y]) => window.dispatch_event(WindowEvent::PointerMoved { position: at(x, y) }),
            ("drag", [x0, y0, x1, y1]) => {
                let (from, to) = (at(x0, y0), at(x1, y1));
                window.dispatch_event(WindowEvent::PointerMoved { position: from });
                pressed(from);
                window.dispatch_event(WindowEvent::PointerPressed { position: from, button: PointerEventButton::Left });
                for step in 1..=8 {
                    let t = step as f32 / 8.0;
                    let position = slint::LogicalPosition::new(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
                    window.dispatch_event(WindowEvent::PointerMoved { position });
                }
                window.dispatch_event(WindowEvent::PointerReleased { position: to, button: PointerEventButton::Left });
            }
            ("wheel", [x, y, dy]) => window.dispatch_event(WindowEvent::PointerScrolled { position: at(x, y), delta_x: 0.0, delta_y: dy.parse().unwrap_or(0.0) }),
            ("type", _) => {
                for ch in rest.chars() {
                    press(ch.to_string().into());
                }
            }
            ("key", ["return"]) => press(Key::Return.into()),
            ("key", ["tab"]) => press(Key::Tab.into()),
            ("key", ["escape"]) => press(Key::Escape.into()),
            ("key", ["backspace"]) => press(Key::Backspace.into()),
            ("drop", _) => held_app.borrow_mut().add(vec![PathBuf::from(rest)]),
            ("size", [width, height]) => window.set_size(slint::LogicalSize::new(width.parse().unwrap_or(1280.0), height.parse().unwrap_or(820.0))),
            ("shot", [path]) => match window.take_snapshot() {
                Ok(image) => {
                    // À l'échelle logique : une fenêtre de 1280 points, en 1280 pixels, les coordonnées d'un clic se lisent dessus.
                    let scale = (image.width() as f32 / window.size().to_logical(window.scale_factor()).width).round().max(1.0) as usize;
                    let (width, height) = (image.width() as usize / scale, image.height() as usize / scale);
                    let bytes = image.as_bytes();
                    let row = image.width() as usize * 4;
                    let mut small = vec![0u8; width * height * 4];
                    for y in 0..height {
                        for x in 0..width {
                            let mut sum = [0u32; 4];
                            for dy in 0..scale {
                                for dx in 0..scale {
                                    let at = (y * scale + dy) * row + (x * scale + dx) * 4;
                                    for c in 0..4 {
                                        sum[c] += bytes[at + c] as u32;
                                    }
                                }
                            }
                            for c in 0..4 {
                                small[(y * width + x) * 4 + c] = (sum[c] / (scale * scale) as u32) as u8;
                            }
                        }
                    }
                    write_png(path, width as u32, height as u32, true, &small);
                    reply = format!("{width}x{height}");
                }
                Err(e) => reply = format!("capture impossible : {e}"),
            },
            ("quit", _) => {
                let _ = slint::quit_event_loop();
            }
            _ => reply = format!("commande inconnue : {line}"),
        }
        window.request_redraw();
        let (out, ready) = (folder.join("out.tmp"), folder.join("out"));
        let _ = std::fs::write(&out, reply);
        let _ = std::fs::rename(&out, ready);
    });
}
