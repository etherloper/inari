//! Checks GitHub for a newer release and, where Inari was installed with
//! its installer, downloads and runs the new installer.
//!
//! The repository comes from the `repository` field in Cargo.toml. Requests
//! go through the system `curl` (shipped with Windows 10+, macOS and nearly
//! every Linux), which keeps an HTTP stack out of the binary.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The release file the updater installs. Its name ends the same way in
/// every release (see scripts/release.ps1).
const INSTALLER_SUFFIX: &str = "-windows-x64-setup.exe";

/// What the About tab shows about updates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate,
    Available {
        version: String,
        /// None when this copy can't update itself (the portable zip, or a
        /// platform without an installer yet): it then links to the release.
        installer: Option<Installer>,
    },
    Downloading {
        version: String,
        progress: Arc<Progress>,
    },
    /// The installer is starting; Inari quits so it can be replaced.
    Installing,
    /// The repository exists but hasn't published a release yet.
    NoReleases,
    /// Cargo.toml doesn't name a GitHub repository yet.
    NotPublished,
    Failed(String),
}

/// A release's installer, as GitHub lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installer {
    pub url: String,
    pub name: String,
    pub size: u64,
    /// Lowercase hex SHA-256, when GitHub reports one.
    pub sha256: Option<String>,
}

/// Bytes downloaded so far, shared with the download thread.
#[derive(Debug, Default)]
pub struct Progress {
    pub received: AtomicU64,
    pub total: u64,
}

impl PartialEq for Progress {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}
impl Eq for Progress {}

impl Progress {
    pub fn received(&self) -> u64 {
        self.received.load(Ordering::Relaxed)
    }

    /// How much has arrived, from 0 to 1.
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            return 0.0;
        }
        (self.received() as f64 / self.total as f64).clamp(0.0, 1.0) as f32
    }
}

/// `owner/name`, from a `https://github.com/owner/name` repository URL.
pub fn github_repo() -> Option<&'static str> {
    parse_repo(env!("CARGO_PKG_REPOSITORY"))
}

fn parse_repo(url: &str) -> Option<&str> {
    let path = url.trim().trim_end_matches('/').trim_end_matches(".git");
    let path = path.strip_prefix("https://github.com/")?;
    let mut parts = path.split('/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(owner), Some(name), None) if !owner.is_empty() && !name.is_empty() => Some(path),
        _ => None,
    }
}

/// The page a user downloads releases from.
pub fn releases_page(repo: &str) -> String {
    format!("https://github.com/{repo}/releases/latest")
}

pub fn source_page(repo: &str) -> String {
    format!("https://github.com/{repo}")
}

/// Whether this copy was set up by the installer, which leaves its
/// uninstaller beside the executable. The portable zip has none, and
/// running the installer would put a second copy in Program Files.
fn installed_with_installer() -> bool {
    cfg!(windows)
        && std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("unins000.exe")))
            .is_some_and(|uninstaller| uninstaller.is_file())
}

/// Blocking: run it off the UI thread.
pub fn check(repo: &str) -> UpdateStatus {
    match latest_release(repo) {
        Ok(None) => UpdateStatus::NoReleases,
        Ok(Some(release)) => match release_status(&release, installed_with_installer()) {
            Ok(status) => status,
            Err(err) => UpdateStatus::Failed(format!("{err:#}")),
        },
        Err(err) => UpdateStatus::Failed(format!("{err:#}")),
    }
}

fn release_status(release: &Value, can_install: bool) -> Result<UpdateStatus> {
    let tag =
        release["tag_name"].as_str().ok_or_else(|| anyhow!("unexpected response from GitHub"))?;
    if !is_newer(tag, VERSION) {
        return Ok(UpdateStatus::UpToDate);
    }
    let installer = if can_install { find_installer(release) } else { None };
    Ok(UpdateStatus::Available { version: tag.trim_start_matches('v').to_owned(), installer })
}

fn find_installer(release: &Value) -> Option<Installer> {
    release["assets"].as_array()?.iter().find_map(|asset| {
        let name = asset["name"].as_str()?;
        if !name.ends_with(INSTALLER_SUFFIX) {
            return None;
        }
        Some(Installer {
            url: asset["browser_download_url"].as_str()?.to_owned(),
            name: name.to_owned(),
            size: asset["size"].as_u64().unwrap_or(0),
            sha256: asset["digest"]
                .as_str()
                .and_then(|d| d.strip_prefix("sha256:"))
                .map(str::to_ascii_lowercase),
        })
    })
}

fn curl() -> Command {
    let mut command = Command::new("curl");
    #[cfg(windows)]
    {
        // Release builds have no console; don't flash one up for curl.
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// The newest release, or None when there are no releases.
fn latest_release(repo: &str) -> Result<Option<Value>> {
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let output = curl()
        .args([
            "--silent",
            "--show-error",
            "--location",
            "--max-time",
            "10",
            "--header",
            "Accept: application/vnd.github+json",
            "--user-agent",
            "Inari",
            "--write-out",
            "\n%{http_code}",
            &url,
        ])
        .output()
        .context("couldn't run curl")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("{}", stderr.trim().trim_start_matches("curl: "));
    }
    let body = String::from_utf8_lossy(&output.stdout);
    let (body, status) = body.rsplit_once('\n').ok_or_else(|| anyhow!("empty response"))?;
    match status.trim() {
        "200" => serde_json::from_str(body).map(Some).context("unexpected response from GitHub"),
        "404" => Ok(None),
        "403" | "429" => bail!("GitHub is rate-limiting requests; try again later"),
        other => bail!("GitHub answered with HTTP {other}"),
    }
}

/// Downloads the installer into a temporary folder, reporting progress,
/// and checks it against GitHub's checksum. Blocking.
pub fn download(installer: &Installer, progress: &Progress) -> Result<PathBuf> {
    let dir = std::env::temp_dir().join("inari-update");
    std::fs::create_dir_all(&dir).context("couldn't create a download folder")?;
    let path = dir.join(&installer.name);
    let mut child = curl()
        .args([
            "--silent",
            "--show-error",
            "--location",
            "--fail",
            "--user-agent",
            "Inari",
            "--output",
        ])
        .arg(&path)
        .arg(&installer.url)
        .stderr(Stdio::piped())
        .spawn()
        .context("couldn't run curl")?;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if let Ok(meta) = std::fs::metadata(&path) {
            progress.received.store(meta.len(), Ordering::Relaxed);
        }
        std::thread::sleep(Duration::from_millis(150));
    };
    if !status.success() {
        let mut stderr = String::new();
        if let Some(mut pipe) = child.stderr.take() {
            use std::io::Read as _;
            let _ = pipe.read_to_string(&mut stderr);
        }
        bail!("download failed: {}", stderr.trim().trim_start_matches("curl: "));
    }
    progress.received.store(progress.total, Ordering::Relaxed);
    if let Some(expected) = &installer.sha256 {
        let actual = sha256_file(&path)?;
        if &actual != expected {
            let _ = std::fs::remove_file(&path);
            bail!("the download was damaged (checksum mismatch); try again");
        }
    }
    Ok(path)
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path).context("couldn't read the download")?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher).context("couldn't read the download")?;
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Starts the installer to upgrade in place. It shows only its progress,
/// asks for admin rights if the install needs them, closes Inari if it's
/// still running, and starts the new version when it's done (see
/// `IsUpdating` in installer/inari.iss).
pub fn run_installer(path: &Path) -> Result<()> {
    Command::new(path)
        .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/update=1"])
        .spawn()
        .context("couldn't start the installer")?;
    Ok(())
}

/// Compares dotted versions numerically ("v1.10.0" > "1.9.2"). Pre-release
/// suffixes ("-beta.1") are ignored.
fn is_newer(candidate: &str, current: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> {
        let v = v.trim().trim_start_matches('v');
        let v = v.split(['-', '+']).next().unwrap_or(v);
        v.split('.').map(|part| part.parse().unwrap_or(0)).collect()
    };
    let (a, b) = (parse(candidate), parse(current));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_repository_urls() {
        assert_eq!(parse_repo("https://github.com/someone/inari"), Some("someone/inari"));
        assert_eq!(parse_repo("https://github.com/someone/inari.git/"), Some("someone/inari"));
        assert_eq!(parse_repo(""), None);
        assert_eq!(parse_repo("https://gitlab.com/someone/inari"), None);
        assert_eq!(parse_repo("https://github.com/someone"), None);
    }

    #[test]
    fn compares_versions() {
        assert!(is_newer("v0.2.0", "0.1.0"));
        assert!(is_newer("1.10.0", "1.9.2"));
        assert!(is_newer("1.0.1", "1.0"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("v0.1.0-beta.2", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
    }

    #[test]
    fn finds_the_installer_in_a_release() {
        let release: Value = serde_json::from_str(
            r#"{"tag_name": "v99.0.0", "assets": [
                {"name": "inari-99.0.0-windows-x64.zip", "size": 5,
                 "browser_download_url": "https://example.com/zip"},
                {"name": "inari-99.0.0-windows-x64-setup.exe", "size": 7,
                 "digest": "sha256:ABCD",
                 "browser_download_url": "https://example.com/setup"}
            ]}"#,
        )
        .unwrap();
        let installer = Installer {
            url: "https://example.com/setup".into(),
            name: "inari-99.0.0-windows-x64-setup.exe".into(),
            size: 7,
            sha256: Some("abcd".into()),
        };
        assert_eq!(
            release_status(&release, true).unwrap(),
            UpdateStatus::Available { version: "99.0.0".into(), installer: Some(installer) }
        );
        // A portable copy is only pointed at the release.
        assert_eq!(
            release_status(&release, false).unwrap(),
            UpdateStatus::Available { version: "99.0.0".into(), installer: None }
        );
    }

    #[test]
    fn hashes_files() {
        let path = std::env::temp_dir().join("inari-sha256-test.txt");
        std::fs::write(&path, "abc").unwrap();
        assert_eq!(
            sha256_file(&path).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let _ = std::fs::remove_file(path);
    }

    /// Downloads Inari's latest installer and checks its checksum. Talks to
    /// GitHub: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn downloads_the_latest_installer() {
        let release = latest_release("etherloper/inari").unwrap().unwrap();
        let installer = find_installer(&release).expect("no installer in the latest release");
        assert!(installer.sha256.is_some());
        let progress = Progress { received: 0.into(), total: installer.size };
        let path = download(&installer, &progress).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), installer.size);
        assert_eq!(progress.received(), installer.size);
        let _ = std::fs::remove_file(path);
    }

    /// Talks to GitHub, so it only runs when asked: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn checks_a_real_repository() {
        let status = check("mpv-player/mpv");
        assert!(
            matches!(status, UpdateStatus::Available { .. } | UpdateStatus::UpToDate),
            "{status:?}"
        );
    }
}
