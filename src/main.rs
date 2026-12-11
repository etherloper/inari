// Release builds are GUI apps on Windows: no console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod epg;
mod iptv;
mod mpv;
mod net;
mod player;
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
