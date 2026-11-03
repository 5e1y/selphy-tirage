//! Ce que l'app demande à Gutenprint et selphy_print, qu'elle ne contient pas : installation sans sudo,
//! présence de l'imprimante, filtre et backend. `lp` n'est pas utilisé : créer une file CUPS demande des droits.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::engine::{self, Page, Rgb};

const VENDOR_CANON: u16 = 0x04a9;

/// Un modèle pris en charge. Identifiant USB, nom Gutenprint et famille de backend viennent des tables de selphy_print
/// (`backend_canonselphy.c`, `backend_canonselphyneo.c`).
pub struct Model {
    pub name: &'static str,
    product: u16,
    gutenprint: &'static str,
    backend: &'static str,
    /// Le backend de cette famille sait donner l'état et la cartouche (`-s`).
    pub reports: bool,
}

const fn legacy(name: &'static str, product: u16, gutenprint: &'static str) -> Model {
    Model { name, product, gutenprint, backend: "canonselphy", reports: false }
}

const fn neo(name: &'static str, product: u16, gutenprint: &'static str) -> Model {
    Model { name, product, gutenprint, backend: "canonselphyneo", reports: true }
}

pub const MODELS: [Model; 9] = [
    legacy("CP800", 0x3214, "canon-cp800"),
    legacy("CP810", 0x3256, "canon-cp810"),
    neo("CP820", 0x327b, "canon-cp820"),
    legacy("CP900", 0x3255, "canon-cp900"),
    neo("CP910", 0x327a, "canon-cp910"),
    neo("CP1000", 0x32ae, "canon-cp1000"),
    neo("CP1200", 0x32b1, "canon-cp1200"),
    neo("CP1300", 0x32db, "canon-cp1300"),
    neo("CP1500", 0x3302, "canon-cp1500"),
];

/// Le modèle en cours : le dernier vu, enregistré dans les réglages. La CP1300 tant qu'aucune n'a été branchée.
static CURRENT: AtomicUsize = AtomicUsize::new(7);

pub fn model() -> &'static Model {
    &MODELS[CURRENT.load(Ordering::Relaxed)]
}

/// Dit si le modèle en cours vient de changer.
pub fn set_model(name: &str) -> bool {
    let Some(index) = MODELS.iter().position(|m| m.name == name) else { return false };
    CURRENT.swap(index, Ordering::Relaxed) != index
}

pub const PAGE_NAME: &str = "Postcard";
const INSTALLER: &str = include_str!("../scripts/install-drivers.sh");

/// Sans espace : le préfixe est compilé en dur dans le filtre, et autotools n'en supporte pas.
pub fn home() -> PathBuf {
    if let Some(forced) = std::env::var_os("SELPHY_HOME") {
        return PathBuf::from(forced);
    }
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Library/SelphyTirage")
}

fn filter() -> PathBuf {
    home().join("gutenprint/cups/filter/rastertogutenprint.5.3")
}

fn backend() -> PathBuf {
    home().join("gutenprint/cups/backend/gutenprint53+usb")
}

pub fn ppd() -> PathBuf {
    home().join(format!("ppd/stp-{}.5.3.ppd", model().gutenprint))
}

/// Une installation d'avant ce modèle n'a pas son PPD : il se génère en un instant, sans rien recompiler.
fn ensure_ppd() -> Result<(), String> {
    if ppd().exists() {
        return Ok(());
    }
    let tools = fake_source().unwrap_or_else(home);
    let folder = home().join("ppd");
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let done = Command::new(tools.join("gutenprint/sbin/cups-genppd.5.3")).arg("-Z").arg("-p").arg(&folder).arg(model().gutenprint).output().map_err(|e| format!("PPD : {e}"))?;
    if done.status.success() && ppd().exists() { Ok(()) } else { Err(format!("PPD de la {} introuvable.", model().name)) }
}

/// Le banc de test : imprimante et installation simulées, rien ne part vers un vrai matériel.
pub fn fake_source() -> Option<PathBuf> {
    std::env::var_os("SELPHY_FAKE").map(PathBuf::from)
}

pub fn installed() -> bool {
    home().join("installed.ok").exists() && filter().exists() && backend().exists()
}

pub fn page() -> Result<Page, String> {
    ensure_ppd()?;
    Page::read(&ppd(), PAGE_NAME)
}

pub fn apple_tools_present() -> bool {
    let tools = Path::new("/Library/Developer/CommandLineTools/usr/bin/clang").exists();
    tools || Command::new("/usr/bin/xcode-select").arg("-p").output().is_ok_and(|o| o.status.success())
}

/// Ouvre la boîte de dialogue système qui installe les outils de ligne de commande.
pub fn install_apple_tools() {
    let _ = Command::new("/usr/bin/xcode-select").arg("--install").status();
}

pub enum Installed {
    Done,
    NeedsAppleTools,
    Failed(String),
}

/// Lance l'installateur, `step` recevant (k, n, libellé) à chaque étape. Le journal reste dans le dossier.
pub fn install(mut step: impl FnMut(u32, u32, &str)) -> Installed {
    let root = home();
    if fake_source().is_some() {
        for (k, label) in [(1, "Téléchargement des sources"), (2, "Compilation de libusb"), (3, "Configuration de Gutenprint"), (4, "Compilation de Gutenprint et de selphy_print"), (5, "Installation dans le dossier de l'app"), (6, "Génération des PPD")] {
            step(k, 6, label);
            std::thread::sleep(Duration::from_millis(700));
        }
        let made = (|| -> std::io::Result<()> {
            std::fs::create_dir_all(filter().parent().expect("dossier"))?;
            std::fs::create_dir_all(backend().parent().expect("dossier"))?;
            std::fs::create_dir_all(ppd().parent().expect("dossier"))?;
            std::fs::write(filter(), "")?;
            std::fs::write(backend(), "")?;
            std::fs::write(root.join("installed.ok"), "")
        })();
        return match made {
            Ok(()) => Installed::Done,
            Err(e) => Installed::Failed(e.to_string()),
        };
    }
    if let Err(e) = std::fs::create_dir_all(&root) {
        return Installed::Failed(e.to_string());
    }
    let script = root.join("install-drivers.sh");
    let log = root.join("install.log");
    let opened = (|| -> std::io::Result<(std::fs::File, std::process::Child)> {
        std::fs::write(&script, INSTALLER)?;
        let file = std::fs::File::create(&log)?;
        let child = Command::new("/bin/bash").arg(&script).arg(&root).env_clear().env("HOME", std::env::var_os("HOME").unwrap_or_default()).env("LANG", "en_US.UTF-8").stdout(Stdio::piped()).stderr(file.try_clone()?).spawn()?;
        Ok((file, child))
    })();
    let (mut file, mut child) = match opened {
        Ok(pair) => pair,
        Err(e) => return Installed::Failed(e.to_string()),
    };
    for line in BufReader::new(child.stdout.take().expect("sortie")).lines().map_while(Result::ok) {
        let _ = writeln!(file, "{line}");
        if let Some(rest) = line.strip_prefix("STEP ") {
            let mut parts = rest.splitn(3, ' ');
            if let (Some(k), Some(n), Some(label)) = (parts.next(), parts.next(), parts.next()) {
                step(k.parse().unwrap_or(0), n.parse().unwrap_or(1), label);
            }
        }
    }
    match child.wait().map(|s| s.code()) {
        Ok(Some(0)) if installed() => Installed::Done,
        Ok(Some(3)) => Installed::NeedsAppleTools,
        other => {
            let tail = std::fs::read_to_string(&log).unwrap_or_default();
            let tail: Vec<&str> = tail.lines().rev().take(4).collect();
            let tail: Vec<&str> = tail.into_iter().rev().collect();
            Installed::Failed(format!("Échec ({other:?}). Journal : {}\n{}", log.display(), tail.join("\n")))
        }
    }
}

/// Quelle SELPHY est branchée et allumée ? Lire la liste USB ne la réclame pas.
pub fn detect() -> Option<&'static Model> {
    if fake_source().is_some() {
        if std::env::var("SELPHY_FAKE_PRINTER").as_deref() == Ok("absente") {
            return None;
        }
        let name = std::env::var("SELPHY_FAKE_MODEL").unwrap_or_else(|_| "CP1300".to_string());
        return MODELS.iter().find(|m| m.name == name);
    }
    let mut devices = nusb::list_devices().ok()?;
    devices.find(|d| d.vendor_id() == VENDOR_CANON).and_then(|first| {
        std::iter::once(first).chain(devices).find_map(|d| MODELS.iter().find(|m| d.vendor_id() == VENDOR_CANON && m.product == d.product_id()))
    })
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Status {
    pub state: String,
    pub media: String,
    pub error: String,
}

/// Demande l'état au backend, borné dans le temps : il réclame l'interface USB le temps de répondre.
pub fn status() -> Option<Status> {
    if fake_source().is_some() {
        return model().reports.then(|| Status { state: "Idle".into(), media: "P".into(), error: String::new() });
    }
    if !model().reports {
        return None;
    }
    let mut child = Command::new(backend())
        .arg("-s")
        .env("BACKEND", model().backend)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let stderr = child.stderr.take()?;
    let reader = std::thread::spawn(move || {
        let mut status = Status::default();
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if let Some(v) = line.strip_prefix("INFO: Printer state: ") {
                status.state = v.trim().to_string();
            } else if let Some(v) = line.strip_prefix("INFO: Media type: ") {
                status.media = v.trim().to_string();
            } else if let Some(v) = line.strip_prefix("INFO: Printer error: ") {
                status.error = v.trim().to_string();
            }
        }
        status
    });
    let started = Instant::now();
    while child.try_wait().ok()?.is_none() {
        if started.elapsed() > Duration::from_secs(30) {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    reader.join().ok()
}

/// raster -> rastertogutenprint -> spool, relu avant de l'envoyer.
pub fn render_spool(image: &Rgb, page: &Page) -> Result<Vec<u8>, String> {
    let folder = temp_folder()?;
    let raster = folder.join("page.ras");
    let result = (|| {
        std::fs::write(&raster, engine::raster_bytes(image, page)).map_err(|e| e.to_string())?;
        let name = &page.name;
        let options = format!("ColorModel=RGB Resolution=300dpi StpBorderless=True StpiShrinkOutput=Crop PageSize={name} PageRegion={name}");
        let output = Command::new(filter())
            .args(["1", "selphy", "selphy_tirage", "1", &options])
            .arg(&raster)
            .env("PPD", ppd())
            .output()
            .map_err(|e| format!("Filtre : {e}"))?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        let errors: Vec<&str> = stderr.lines().filter(|l| l.starts_with("ERROR") || l.starts_with("CRIT")).collect();
        if !output.status.success() || !errors.is_empty() {
            return Err(format!("rastertogutenprint a échoué :\n{}", errors.join("\n")));
        }
        engine::check_spool(&output.stdout, page)?;
        Ok(output.stdout)
    })();
    let _ = std::fs::remove_dir_all(&folder);
    result
}

/// Envoie le spool ; le backend rend la main quand le tirage est sorti. `state` reçoit ses étapes.
pub fn send_spool(spool: &[u8], mut state: impl FnMut(&str)) -> Result<(), String> {
    let folder = temp_folder()?;
    let path = folder.join("job.spool");
    let result = (|| {
        std::fs::write(&path, spool).map_err(|e| e.to_string())?;
        let mut child = Command::new(backend())
            .arg(&path)
            .env("BACKEND", model().backend)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Backend : {e}"))?;
        let mut last_error = String::new();
        for line in BufReader::new(child.stderr.take().expect("erreurs")).lines().map_while(Result::ok) {
            if let Some(v) = line.strip_prefix("ERROR: ") {
                last_error = v.to_string();
            } else if let Some(v) = line.strip_prefix("INFO: ") {
                state(v.strip_prefix("Printer state: ").unwrap_or(v));
            }
        }
        let code = child.wait().map_err(|e| e.to_string())?;
        if code.success() {
            Ok(())
        } else if last_error.is_empty() {
            Err(format!("Le backend a échoué ({code})"))
        } else {
            Err(last_error)
        }
    })();
    let _ = std::fs::remove_dir_all(&folder);
    result
}

fn temp_folder() -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let folder = std::env::temp_dir().join(format!("selphy-tirage-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    Ok(folder)
}
