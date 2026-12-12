//! Per-user data: where Inari keeps resume positions, recent files and the
//! window's size.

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

/// Where downloads Inari can fetch again (programme guides, channel logos)
/// are kept.
pub fn cache_dir() -> Option<PathBuf> {
    let env = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(target_os = "windows") {
        env("LOCALAPPDATA").map(|dir| dir.join("Inari").join("cache"))
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|home| home.join("Library/Caches/Inari"))
    } else {
        env("XDG_CACHE_HOME")
            .or_else(|| env("HOME").map(|home| home.join(".cache")))
            .map(|dir| dir.join("inari"))
    }
}

fn last_channels_file() -> Option<PathBuf> {
    data_dir().map(|dir| dir.join("channels.txt"))
}

/// The channel last watched from each channel playlist, as
/// (playlist, channel URL).
fn load_last_channels() -> Vec<(String, String)> {
    let Some(file) = last_channels_file() else { return Vec::new() };
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(list, channel)| (list.to_owned(), channel.to_owned()))
        .collect()
}

/// The channel last watched from the playlist at `list`.
pub fn last_channel(list: &str) -> Option<String> {
    load_last_channels().into_iter().find(|(l, _)| l == list).map(|(_, channel)| channel)
}

pub fn save_last_channel(list: &str, channel: &str) {
    let Some(file) = last_channels_file() else { return };
    let mut entries = load_last_channels();
    entries.retain(|(l, _)| l != list);
    entries.insert(0, (list.to_owned(), channel.to_owned()));
    entries.truncate(RECENT_LIMIT * 2);
    let text: String = entries.iter().map(|(l, c)| format!("{l}\t{c}\n")).collect();
    write(&file, &text);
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
            // Links are kept; files that have since gone are dropped.
            .filter(|p| crate::player::is_url(&p.to_string_lossy()) || p.exists())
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

/// Takes `path` off the recent list, on disk too.
pub fn forget_recent(recent: &mut Vec<PathBuf>, path: &Path) {
    let before = recent.len();
    recent.retain(|p| p != path);
    if recent.len() != before {
        save_recent(recent);
    }
}

/// Forgets the channel last watched from the playlist at `list`.
pub fn forget_last_channel(list: &str) {
    let Some(file) = last_channels_file() else { return };
    let mut entries = load_last_channels();
    let before = entries.len();
    entries.retain(|(l, _)| l != list);
    if entries.len() != before {
        let text: String = entries.iter().map(|(l, c)| format!("{l}\t{c}\n")).collect();
        write(&file, &text);
    }
}

/// How a channel list is arranged: its favourite channels (by URL), the
/// order its categories go in, and the categories hidden.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListLayout {
    pub favourites: Vec<String>,
    pub group_order: Vec<String>,
    pub hidden_groups: Vec<String>,
}

impl ListLayout {
    fn parse(text: &str) -> Self {
        let mut layout = Self::default();
        for (kind, value) in text.lines().filter_map(|line| line.split_once('\t')) {
            let value = value.to_owned();
            match kind {
                "favourite" => layout.favourites.push(value),
                "group" => layout.group_order.push(value),
                "hidden" => layout.hidden_groups.push(value),
                _ => {}
            }
        }
        layout
    }

    fn format(&self) -> String {
        let lines = |kind: &str, values: &[String]| -> String {
            values.iter().map(|v| format!("{kind}\t{v}\n")).collect()
        };
        lines("favourite", &self.favourites)
            + &lines("group", &self.group_order)
            + &lines("hidden", &self.hidden_groups)
    }
}

/// Where the layout of the channel list at `list` is kept: one file per
/// list, named by a hash of its address (which may hold a password).
fn layout_file(list: &str) -> Option<PathBuf> {
    use sha2::Digest as _;
    let hash = sha2::Sha256::digest(list.as_bytes());
    let name: String = hash[..12].iter().map(|b| format!("{b:02x}")).collect();
    data_dir().map(|dir| dir.join("lists").join(format!("{name}.txt")))
}

pub fn load_layout(list: &str) -> ListLayout {
    layout_file(list)
        .and_then(|file| std::fs::read_to_string(file).ok())
        .map(|text| ListLayout::parse(&text))
        .unwrap_or_default()
}

pub fn save_layout(list: &str, layout: &ListLayout) {
    let Some(file) = layout_file(list) else { return };
    if *layout == ListLayout::default() {
        forget_layout(list);
    } else {
        write(&file, &layout.format());
    }
}

pub fn forget_layout(list: &str) {
    let Some(file) = layout_file(list) else { return };
    if let Err(err) = std::fs::remove_file(&file)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!("inari: can't remove {}: {err}", file.display());
    }
}

fn login_file() -> Option<PathBuf> {
    data_dir().map(|dir| dir.join("account.txt"))
}

/// Remembers an Xtream sign-in for next time, its password sealed (see
/// `secret`).
pub fn save_login(account: &crate::xtream::Account) {
    let Some(file) = login_file() else { return };
    let Some(password) = crate::secret::seal(&account.password) else {
        eprintln!("inari: can't protect the password, so it isn't saved");
        return;
    };
    let text = format!(
        "server\t{}\nusername\t{}\npassword\t{password}\n",
        account.server, account.username
    );
    write(&file, &text);
}

/// The Xtream sign-in saved last time, if it can still be read.
pub fn load_login() -> Option<crate::xtream::Account> {
    let text = std::fs::read_to_string(login_file()?).ok()?;
    let field = |name: &str| {
        text.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix('\t')).map(str::to_owned)
    };
    let password = crate::secret::open(&field("password")?)?;
    crate::xtream::Account::new(&field("server")?, &field("username")?, &password)
}

/// Whether an Xtream sign-in is kept.
pub fn has_login() -> bool {
    login_file().is_some_and(|file| file.exists())
}

pub fn forget_login() {
    let Some(file) = login_file() else { return };
    if let Err(err) = std::fs::remove_file(&file)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!("inari: can't remove {}: {err}", file.display());
    }
}

/// Empties the recent-files list, on disk too.
pub fn clear_recent(recent: &mut Vec<PathBuf>) {
    recent.clear();
    save_recent(recent);
}

fn save_recent(recent: &[PathBuf]) {
    let Some(file) = recent_file() else { return };
    let text: String = recent.iter().map(|p| format!("{}\n", p.display())).collect();
    write(&file, &text);
}

/// The window's size when Inari last closed, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowSize {
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}

fn window_file() -> Option<PathBuf> {
    data_dir().map(|dir| dir.join("window.txt"))
}

pub fn load_window_size() -> Option<WindowSize> {
    let file = window_file()?;
    match std::fs::read_to_string(&file) {
        Ok(text) => parse_window_size(&text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => {
            eprintln!("inari: can't read {}: {err}", file.display());
            None
        }
    }
}

pub fn save_window_size(size: WindowSize) {
    let Some(file) = window_file() else { return };
    write(&file, &format_window_size(size));
}

/// "960 540", followed by " maximized" if the window was.
fn format_window_size(size: WindowSize) -> String {
    let maximized = if size.maximized { " maximized" } else { "" };
    format!("{} {}{maximized}\n", size.width.round(), size.height.round())
}

fn parse_window_size(text: &str) -> Option<WindowSize> {
    let mut words = text.split_whitespace();
    let width: f32 = words.next()?.parse().ok()?;
    let height: f32 = words.next()?.parse().ok()?;
    let maximized = words.next() == Some("maximized");
    let valid = |v: f32| v.is_finite() && v > 0.0;
    (valid(width) && valid(height)).then_some(WindowSize { width, height, maximized })
}

fn write(file: &Path, text: &str) {
    let result = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(file, text));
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
    fn list_layout_round_trips() {
        let layout = ListLayout {
            favourites: vec!["http://example.com/1.ts".to_owned()],
            group_order: vec!["News".to_owned(), "UK | Sport".to_owned()],
            hidden_groups: vec!["Radio".to_owned()],
        };
        assert_eq!(ListLayout::parse(&layout.format()), layout);
        assert_eq!(ListLayout::parse(""), ListLayout::default());
    }

    #[test]
    fn window_size_round_trips() {
        let size = WindowSize { width: 1280.0, height: 720.0, maximized: true };
        assert_eq!(parse_window_size(&format_window_size(size)), Some(size));
        let size = WindowSize { maximized: false, ..size };
        assert_eq!(format_window_size(size), "1280 720\n");
        assert_eq!(parse_window_size("1280 720\n"), Some(size));
        assert_eq!(parse_window_size("nonsense"), None);
        assert_eq!(parse_window_size("0 720"), None);
    }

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
