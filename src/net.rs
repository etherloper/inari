//! Downloads through the system `curl` (shipped with Windows 10+, macOS and
//! nearly every Linux), so Inari carries no TLS stack of its own.

use std::io::{BufRead, BufReader, Read as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use anyhow::{Context as _, Result, bail};
use sha2::{Digest as _, Sha256};

pub fn curl() -> Command {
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

/// Downloads `url` to `dest`, replacing it only once the download is whole.
/// Blocking.
pub fn download(url: &str, dest: &Path, max_time: Duration) -> Result<()> {
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("couldn't create {}", dir.display()))?;
    }
    let partial = dest.with_extension("part");
    let output = curl()
        .args(["--silent", "--show-error", "--location", "--fail", "--compressed"])
        .args(["--connect-timeout", "15", "--max-time", &max_time.as_secs().to_string()])
        .args(["--user-agent", "Inari", "--output"])
        .arg(&partial)
        .arg(url)
        .output()
        .context("couldn't run curl")?;
    if !output.status.success() {
        let _ = std::fs::remove_file(&partial);
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("{}", stderr.trim().trim_start_matches("curl: "));
    }
    std::fs::rename(&partial, dest).context("couldn't save the download")
}

/// Downloads several files at once, skipping any that fail. Blocking.
pub fn download_all(items: &[(String, PathBuf)], max_time: Duration) {
    let Some(dir) = items.first().and_then(|(_, dest)| dest.parent()) else { return };
    let _ = std::fs::create_dir_all(dir);
    let mut command = curl();
    command
        .args(["--silent", "--location", "--fail", "--parallel", "--parallel-max", "8"])
        .args(["--connect-timeout", "10", "--max-time", &max_time.as_secs().to_string()])
        .args(["--user-agent", "Inari"]);
    for (url, dest) in items {
        command.arg("--output").arg(dest).arg(url);
    }
    let _ = command.output();
}

/// Where a download of `url` is cached, under `kind` in the cache folder.
pub fn cache_path(kind: &str, url: &str, extension: &str) -> Option<PathBuf> {
    let hash = Sha256::digest(url.as_bytes());
    let name: String = hash[..12].iter().map(|b| format!("{b:02x}")).collect();
    Some(crate::storage::cache_dir()?.join(kind).join(format!("{name}.{extension}")))
}

/// Whether `path` was saved within `age`.
pub fn is_fresh(path: &Path, age: Duration) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|elapsed| elapsed < age)
}

/// Opens a downloaded file for reading, unzipping it if it's gzipped
/// (guides are often `.xml.gz`, whatever their name says).
pub fn open_maybe_gzipped(path: &Path) -> Result<Box<dyn BufRead + Send>> {
    let mut file =
        std::fs::File::open(path).with_context(|| format!("couldn't open {}", path.display()))?;
    let mut magic = [0u8; 2];
    let gzipped = file.read(&mut magic).is_ok_and(|n| n == 2 && magic == [0x1f, 0x8b]);
    let file = std::fs::File::open(path)?;
    Ok(if gzipped {
        Box::new(BufReader::new(flate2::read::MultiGzDecoder::new(BufReader::new(file))))
    } else {
        Box::new(BufReader::with_capacity(1 << 16, file))
    })
}
