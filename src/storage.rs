//! Per-user data: where Inari keeps resume positions and recent files.

use std::path::{Path, PathBuf};

const RECENT_LIMIT: usize = 10;

/// `%APPDATA%\Inari`, `~/Library/Application Support/Inari` or
/// `$XDG_DATA_HOME/inari` (falling back to `~/.local/share/inari`).
pub fn data_dir() -> Option<PathBuf> {
    let env = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(target_os = "windows") {
        env("APPDATA").map(|dir| dir.join("Inari"))
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|home| home.join("Library/Application Support/Inari"))
    } else {
        env("XDG_DATA_HOME")
            .or_else(|| env("HOME").map(|home| home.join(".local/share")))
            .map(|dir| dir.join("inari"))
    }
}

pub fn watch_later_dir() -> Option<PathBuf> {
    let dir = data_dir()?.join("watch_later");
    match std::fs::create_dir_all(&dir) {
        Ok(()) => Some(dir),
        Err(err) => {
            eprintln!("inari: can't create {}: {err}", dir.display());
            None
        }
    }
}

fn recent_file() -> Option<PathBuf> {
    data_dir().map(|dir| dir.join("recent.txt"))
}

pub fn load_recent() -> Vec<PathBuf> {
    let Some(file) = recent_file() else { return Vec::new() };
    match std::fs::read_to_string(&file) {
        Ok(text) => text
            .lines()
            .filter(|l| !l.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.exists())
            .collect(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(err) => {
            eprintln!("inari: can't read {}: {err}", file.display());
            Vec::new()
        }
    }
}

/// Moves `path` to the front of `recent`, trimming the list, and saves it.
pub fn push_recent(recent: &mut Vec<PathBuf>, path: &Path) {
    remember(recent, path);
    save_recent(recent);
}

/// Empties the recent-files list, on disk too.
pub fn clear_recent(recent: &mut Vec<PathBuf>) {
    recent.clear();
    save_recent(recent);
}

fn save_recent(recent: &[PathBuf]) {
    let Some(file) = recent_file() else { return };
    let text: String = recent.iter().map(|p| format!("{}\n", p.display())).collect();
    let result = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&file, text));
    if let Err(err) = result {
        eprintln!("inari: can't save {}: {err}", file.display());
    }
}

fn remember(recent: &mut Vec<PathBuf>, path: &Path) {
    recent.retain(|p| p != path);
    recent.insert(0, path.to_path_buf());
    recent.truncate(RECENT_LIMIT);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remember_dedupes_and_caps() {
        let mut recent: Vec<PathBuf> =
            (0..RECENT_LIMIT).map(|i| PathBuf::from(format!("{i}.mkv"))).collect();
        remember(&mut recent, Path::new("3.mkv"));
        assert_eq!(recent[0], PathBuf::from("3.mkv"));
        assert_eq!(recent.len(), RECENT_LIMIT);
        remember(&mut recent, Path::new("new.mkv"));
        assert_eq!(recent[0], PathBuf::from("new.mkv"));
        assert_eq!(recent.len(), RECENT_LIMIT);
        assert_eq!(recent.iter().filter(|p| p.as_path() == Path::new("3.mkv")).count(), 1);
    }
}
