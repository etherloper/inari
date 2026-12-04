//! Checks GitHub for a newer release.
//!
//! The repository comes from the `repository` field in Cargo.toml, so update
//! checks start working as soon as that points at the published GitHub repo.
//! The request goes through the system `curl` (shipped with Windows 10+,
//! macOS and nearly every Linux), which keeps an HTTP stack out of the binary.

use std::process::Command;

use anyhow::{Context as _, Result, anyhow, bail};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What the About tab shows about updates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate,
    Available {
        version: String,
    },
    /// The repository exists but hasn't published a release yet.
    NoReleases,
    /// Cargo.toml doesn't name a GitHub repository yet.
    NotPublished,
    Failed(String),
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

/// Blocking: run it off the UI thread.
pub fn check(repo: &str) -> UpdateStatus {
    match latest_tag(repo) {
        Ok(None) => UpdateStatus::NoReleases,
        Ok(Some(tag)) if is_newer(&tag, VERSION) => {
            UpdateStatus::Available { version: tag.trim_start_matches('v').to_owned() }
        }
        Ok(Some(_)) => UpdateStatus::UpToDate,
        Err(err) => UpdateStatus::Failed(format!("{err:#}")),
    }
}

/// The newest release's tag, or None when there are no releases.
fn latest_tag(repo: &str) -> Result<Option<String>> {
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let mut command = Command::new("curl");
    command.args([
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
    ]);
    #[cfg(windows)]
    {
        // Release builds have no console; don't flash one up for curl.
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command.output().context("couldn't run curl")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("{}", stderr.trim().trim_start_matches("curl: "));
    }
    let body = String::from_utf8_lossy(&output.stdout);
    let (body, status) = body.rsplit_once('\n').ok_or_else(|| anyhow!("empty response"))?;
    match status.trim() {
        "200" => json_string(body, "tag_name")
            .map(Some)
            .ok_or_else(|| anyhow!("unexpected response from GitHub")),
        "404" => Ok(None),
        "403" | "429" => bail!("GitHub is rate-limiting requests; try again later"),
        other => bail!("GitHub answered with HTTP {other}"),
    }
}

/// The string value of the first `"key": "value"` pair: enough for the
/// flat fields we read, without a JSON parser.
fn json_string(json: &str, key: &str) -> Option<String> {
    let after_key = &json[json.find(&format!("\"{key}\""))? + key.len() + 2..];
    let value = after_key.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    Some(value[..value.find('"')?].to_owned())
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

    #[test]
    fn reads_json_strings() {
        let json = r#"{"url": "x", "tag_name" : "v1.2.3", "name": "Inari 1.2.3"}"#;
        assert_eq!(json_string(json, "tag_name").as_deref(), Some("v1.2.3"));
        assert_eq!(json_string(json, "missing"), None);
    }
}
