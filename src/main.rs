// Release builds are GUI apps on Windows: no console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod epg;
mod iptv;
mod mpv;
mod net;
mod player;
mod secret;
mod settings;
mod storage;
mod ui;
mod update;
mod video;
#[cfg(windows)]
mod video_host;
mod xtream;

use std::path::PathBuf;

use gpui::{Application, Menu, MenuItem};

fn main() {
    record_crashes();
    // Files passed on the command line (or via "Open with") start playing.
    let paths: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();

    Application::new().with_assets(assets::Assets).run(move |cx| {
        cx.set_global(settings::Settings::load());
        cx.bind_keys(ui::key_bindings());
        cx.on_action(|_: &ui::Quit, cx| cx.quit());
        cx.set_menus(vec![
            Menu {
                name: "Inari".into(),
                items: vec![
                    MenuItem::action("Settings…", ui::OpenSettings),
                    MenuItem::separator(),
                    MenuItem::action("Quit Inari", ui::Quit),
                ],
            },
            Menu {
                name: "File".into(),
                items: vec![
                    MenuItem::action("Open…", ui::OpenFile),
                    MenuItem::action("Open URL…", ui::OpenUrl),
                ],
            },
            Menu {
                name: "Playback".into(),
                items: vec![
                    MenuItem::action("Play/Pause", ui::TogglePause),
                    MenuItem::action("Next File", ui::NextFile),
                    MenuItem::action("Previous File", ui::PrevFile),
                    MenuItem::separator(),
                    MenuItem::action("Faster", ui::SpeedUp),
                    MenuItem::action("Slower", ui::SpeedDown),
                    MenuItem::action("Normal Speed", ui::SpeedReset),
                ],
            },
        ]);
        if let Err(err) = ui::open_window(paths, cx) {
            eprintln!("inari: couldn't open a window: {err:#}");
            cx.quit();
            return;
        }
        cx.activate(true);
    });
}

/// Inari has no console on Windows, so a panic would close it without a
/// word: write what happened to `crash.log` in the data folder as well.
fn record_crashes() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        let Some(file) = storage::data_dir().map(|dir| dir.join("crash.log")) else { return };
        let thread = std::thread::current().name().unwrap_or("unnamed").to_owned();
        let backtrace = std::backtrace::Backtrace::force_capture();
        let seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let report = format!(
            "Inari {} crashed (Unix time {seconds}) on thread '{thread}':\n{info}\n\n{backtrace}\n",
            env!("CARGO_PKG_VERSION")
        );
        let _ = std::fs::create_dir_all(file.parent().unwrap_or(&file));
        let _ = std::fs::write(&file, report);
    }));
}
