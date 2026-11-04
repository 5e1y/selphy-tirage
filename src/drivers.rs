//! Ce que l'app demande à Gutenprint et selphy_print, qu'elle ne contient pas : leur téléchargement, déjà compilés, sans sudo ni outil de développement,
//! présence de l'imprimante, filtre et backend. `lp` n'est pas utilisé : créer une file CUPS demande des droits.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::engine::{self, Page, Rgb};
use crate::i18n::{tr, trf};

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
/// Les pilotes de `scripts/build-drivers.sh`, publiés à part des versions de l'app : ils ne changent presque jamais.
const DRIVERS_URL: &str = "https://github.com/5e1y/selphy-tirage/releases/download/drivers-5.3.5/SelphyDrivers-5.3.5-macos-arm64.zip";
const DRIVERS_SHA256: &str = "80bb41038115027cdc364dae920523961699803313a28765f0d715a2a5107ef7";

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
    let done = Command::new(tools.join("gutenprint/sbin/cups-genppd.5.3")).arg("-Z").arg("-p").arg(&folder).arg(model().gutenprint).output().map_err(|e| trf("PPD : {}", &[&e]))?;
    if done.status.success() && ppd().exists() { Ok(()) } else { Err(trf("PPD de la {} introuvable.", &[&model().name])) }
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

/// L'empreinte d'un fichier, sans dépendre d'un outil du système.
pub fn sha256(path: &std::path::Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    Ok(Sha256::digest(&bytes).iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Télécharge les pilotes, les vérifie et les range, `step` recevant (k, n, libellé) à chaque étape.
pub fn install(mut step: impl FnMut(u32, u32, &str)) -> Result<(), String> {
    let root = home();
    if fake_source().is_some() {
        for (k, label) in [(1, tr("Téléchargement des pilotes")), (2, tr("Vérification")), (3, tr("Installation"))] {
            step(k, 3, &label);
            std::thread::sleep(Duration::from_millis(700));
        }
        let made = (|| -> std::io::Result<()> {
            std::fs::create_dir_all(filter().parent().expect("dossier"))?;
            std::fs::create_dir_all(backend().parent().expect("dossier"))?;
            std::fs::write(filter(), "")?;
            std::fs::write(backend(), "")?;
            std::fs::write(root.join("installed.ok"), "")
        })();
        return made.map_err(|e| e.to_string());
    }
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let work = root.join(".pilotes");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir(&work).map_err(|e| e.to_string())?;
    let outcome = (|| -> Result<(), String> {
        let archive = work.join("pilotes.zip");
        step(1, 3, &tr("Téléchargement des pilotes"));
        let url = std::env::var("SELPHY_DRIVERS_URL").unwrap_or_else(|_| DRIVERS_URL.to_string());
        let got = Command::new("/usr/bin/curl").args(["-fsSL", "--retry", "2", "--max-time", "120", "-o"]).arg(&archive).arg(&url).output().map_err(|e| e.to_string())?;
        if !got.status.success() {
            return Err(tr("Téléchargement impossible : vérifie ta connexion à Internet, puis relance l'installation."));
        }
        step(2, 3, &tr("Vérification"));
        if sha256(&archive)? != DRIVERS_SHA256 {
            return Err(tr("Le fichier téléchargé ne correspond pas à son empreinte : relance l'installation."));
        }
        step(3, 3, &tr("Installation"));
        let unpacked = work.join("new");
        let done = Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(&archive).arg(&unpacked).output().map_err(|e| e.to_string())?;
        if !done.status.success() {
            return Err(trf("Décompression impossible : {}", &[&String::from_utf8_lossy(&done.stderr).trim()]));
        }
        let _ = std::fs::remove_file(root.join("installed.ok"));
        for folder in ["gutenprint", "ppd"] {
            let _ = std::fs::remove_dir_all(root.join(folder));
            std::fs::rename(unpacked.join(folder), root.join(folder)).map_err(|e| e.to_string())?;
        }
        std::fs::write(root.join("installed.ok"), "").map_err(|e| e.to_string())
    })();
    let _ = std::fs::remove_dir_all(&work);
    outcome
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
            // Le filtre a été compilé ailleurs : ses données sont à côté de lui.
            .env("STP_DATA_PATH", home().join("gutenprint/share/gutenprint/5.3/xml"))
            .args(["1", "selphy", "selphy_tirage", "1", &options])
            .arg(&raster)
            .env("PPD", ppd())
            .output()
            .map_err(|e| trf("Filtre : {}", &[&e]))?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        let errors: Vec<&str> = stderr.lines().filter(|l| l.starts_with("ERROR") || l.starts_with("CRIT")).collect();
        if !output.status.success() || !errors.is_empty() {
            return Err(trf("rastertogutenprint a échoué :\n{}", &[&errors.join("\n")]));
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
            .map_err(|e| trf("Backend : {}", &[&e]))?;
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
            Err(trf("Le backend a échoué ({})", &[&code]))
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
