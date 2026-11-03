//! Les mises à jour : l'app regarde la dernière version publiée sur GitHub, et ne s'installe qu'au clic.
//! `curl`, `shasum`, `ditto` et `codesign` sont ceux de macOS : aucune dépendance de plus, et le seul échange est cette requête à GitHub.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use slint::ComponentHandle;

use crate::{MainWindow, Ui, drivers};

const FEED: &str = "https://api.github.com/repos/5e1y/selphy-tirage/releases/latest";
const ARCHIVE_SUFFIX: &str = "-macos-arm64.zip";
const BUNDLE_ID: &str = "io.github.selphy-tirage";
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    archive: String,
    digest: String,
}

/// Le banc vise un flux local : rien ne sort sur Internet pendant un test.
fn feed() -> String {
    std::env::var("SELPHY_UPDATE_FEED").unwrap_or_else(|_| FEED.to_string())
}

pub fn feed_forced() -> bool {
    std::env::var_os("SELPHY_UPDATE_FEED").is_some()
}

fn fetch(url: &str) -> Result<Vec<u8>, String> {
    let done = Command::new("/usr/bin/curl").args(["-fsSL", "--max-time", "20", "-H", "Accept: application/vnd.github+json", "-A", "selphy-tirage", url]).output().map_err(|e| e.to_string())?;
    if done.status.success() { Ok(done.stdout) } else { Err(format!("Téléchargement impossible : {url}")) }
}

/// « 1.10.0 » est plus récent que « 1.9.2 » : on compare des nombres, pas des textes.
fn newer(candidate: &str, current: &str) -> bool {
    let parts = |text: &str| -> Vec<u64> { text.split('.').map(|part| part.parse().unwrap_or(0)).collect() };
    parts(candidate) > parts(current)
}

/// La dernière version publiée, si elle est plus récente et complète. Tout échec se tait : sans réseau, l'app imprime pareil.
fn latest() -> Option<Release> {
    let json: serde_json::Value = serde_json::from_slice(&fetch(&feed()).ok()?).ok()?;
    let version = json["tag_name"].as_str()?.trim_start_matches('v').to_string();
    if !newer(&version, env!("CARGO_PKG_VERSION")) {
        return None;
    }
    let asset = |suffix: &str| -> Option<String> {
        json["assets"].as_array()?.iter().find(|a| a["name"].as_str().is_some_and(|n| n.ends_with(suffix)))?["browser_download_url"].as_str().map(str::to_string)
    };
    Some(Release { version, archive: asset(ARCHIVE_SUFFIX)?, digest: asset(".sha256")? })
}

fn run(program: &str, args: &[&std::ffi::OsStr]) -> Result<String, String> {
    let done = Command::new(program).args(args).output().map_err(|e| format!("{program} : {e}"))?;
    if done.status.success() { Ok(String::from_utf8_lossy(&done.stdout).trim().to_string()) } else { Err(format!("{program} a échoué : {}", String::from_utf8_lossy(&done.stderr).trim())) }
}

/// Le développeur qui a signé une app, s'il y en a un : une signature locale n'en nomme aucun.
fn team(bundle: &Path) -> Option<String> {
    let done = Command::new("/usr/bin/codesign").arg("-dv").arg(bundle).output().ok()?;
    let text = String::from_utf8_lossy(&done.stderr).into_owned();
    let line = text.lines().find_map(|line| line.strip_prefix("TeamIdentifier="))?;
    (line != "not set").then(|| line.to_string())
}

/// L'archive vérifiée, puis l'échange des deux apps, qui se défait si le second geste échoue.
fn install(release: &Release) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let bundle = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf).ok_or("L'app ne tourne pas depuis un paquet .app.")?;
    if bundle.to_string_lossy().contains("/AppTranslocation/") {
        return Err("macOS fait tourner l'app depuis un dossier temporaire : glisse-la dans Applications, relance-la, puis réessaie.".into());
    }
    let work = bundle.parent().ok_or("Dossier de l'app introuvable.")?.join(format!(".selphy-maj-{}", std::process::id()));
    std::fs::create_dir(&work).map_err(|_| "Ce dossier n'est pas modifiable : glisse l'app dans Applications, ou mets-la à jour depuis GitHub.".to_string())?;
    let outcome = (|| -> Result<(), String> {
        let archive = work.join("archive.zip");
        std::fs::write(&archive, fetch(&release.archive)?).map_err(|e| e.to_string())?;
        let digest = String::from_utf8_lossy(&fetch(&release.digest)?).split_whitespace().next().unwrap_or("").to_lowercase();
        let actual = run("/usr/bin/shasum", &["-a".as_ref(), "256".as_ref(), archive.as_os_str()])?;
        if digest.is_empty() || !actual.starts_with(&digest) {
            return Err("L'archive téléchargée ne correspond pas à son empreinte : rien n'a été changé.".into());
        }
        let unpacked = work.join("new");
        run("/usr/bin/ditto", &["-x".as_ref(), "-k".as_ref(), archive.as_os_str(), unpacked.as_os_str()])?;
        let fresh = std::fs::read_dir(&unpacked).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "app")).ok_or("Pas d'app dans l'archive.")?;
        let plist = fresh.join("Contents/Info.plist");
        let read = |key: &str| run("/usr/bin/plutil", &["-extract".as_ref(), key.as_ref(), "raw".as_ref(), plist.as_os_str()]);
        if read("CFBundleIdentifier")? != BUNDLE_ID || read("CFBundleShortVersionString")? != release.version {
            return Err("L'archive ne contient pas la bonne app : rien n'a été changé.".into());
        }
        run("/usr/bin/codesign", &["--verify".as_ref(), "--deep".as_ref(), "--strict".as_ref(), fresh.as_os_str()])?;
        // Une app signée par un développeur n'est remplacée que par une app du même développeur.
        if let Some(mine) = team(&bundle)
            && team(&fresh).as_deref() != Some(mine.as_str())
        {
            return Err("L'archive n'est pas signée par le même développeur : rien n'a été changé.".into());
        }
        let old = work.join("old.app");
        std::fs::rename(&bundle, &old).map_err(|e| format!("Remplacement impossible : {e}"))?;
        if let Err(e) = std::fs::rename(&fresh, &bundle) {
            let _ = std::fs::rename(&old, &bundle);
            return Err(format!("Remplacement impossible : {e}"));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&work);
    outcome.map(|()| bundle)
}

/// Rouvre l'app une fois celle-ci fermée. Le banc n'ouvre jamais de fenêtre.
fn relaunch(bundle: &Path) {
    if drivers::fake_source().is_none() {
        let _ = Command::new("/bin/sh").args(["-c", "sleep 1; exec /usr/bin/open \"$0\"", &bundle.to_string_lossy()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    }
}

pub fn watch(window: &MainWindow, busy: Arc<AtomicBool>) {
    let found: Arc<Mutex<Option<Release>>> = Arc::default();
    let (weak, slot) = (window.as_weak(), found.clone());
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        loop {
            if let Some(release) = latest() {
                let version = release.version.clone();
                *slot.lock().expect("version") = Some(release);
                let weak = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak.upgrade() {
                        w.global::<Ui>().set_update_version(version.into());
                    }
                });
            }
            std::thread::sleep(CHECK_EVERY);
        }
    });
    let weak = window.as_weak();
    window.global::<Ui>().on_install_update(move || {
        let Some(window) = weak.upgrade() else { return };
        let ui = window.global::<Ui>();
        let Some(release) = found.lock().expect("version").clone() else { return };
        if busy.load(Ordering::SeqCst) {
            ui.set_message("Un tirage est en cours : la mise à jour attendra qu'il soit sorti.".into());
            return;
        }
        ui.set_updating(true);
        let weak = weak.clone();
        std::thread::spawn(move || {
            let outcome = install(&release);
            let _ = slint::invoke_from_event_loop(move || {
                let Some(window) = weak.upgrade() else { return };
                match outcome {
                    Ok(bundle) => {
                        relaunch(&bundle);
                        let _ = slint::quit_event_loop();
                    }
                    Err(why) => {
                        let ui = window.global::<Ui>();
                        ui.set_updating(false);
                        ui.set_message(format!("La mise à jour n'a pas abouti. {why}").into());
                    }
                }
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::newer;

    #[test]
    fn compare_les_nombres() {
        assert!(newer("1.10.0", "1.9.2"));
        assert!(newer("0.3.0", "0.2.0"));
        assert!(!newer("0.2.0", "0.2.0"));
        assert!(!newer("0.1.9", "0.2.0"));
    }
}
