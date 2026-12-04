# Inari

A cross-platform video player in the spirit of [IINA](https://github.com/iina/iina),
built with Rust, [GPUI](https://www.gpui.rs/) for the interface and
[libmpv](https://mpv.io/) for playback.

## Running

```powershell
cargo run --release -- path\to\video.mkv
```

Inari loads libmpv at runtime, so it builds without any mpv development files.
It looks for the library next to the executable first, then on the system
library path:

| Platform | Library            | Where to get it                                                                 |
| -------- | ------------------ | ------------------------------------------------------------------------------- |
| Windows  | `libmpv-2.dll`     | `mpv-dev-x86_64-*.7z` from [shinchiro/mpv-winbuild-cmake](https://github.com/shinchiro/mpv-winbuild-cmake/releases) |
| macOS    | `libmpv.2.dylib`   | `brew install mpv`                                                              |
| Linux    | `libmpv.so.2`      | `libmpv2` / `mpv-libs` from your package manager                                |

To bundle it with your build, put the file in `vendor/mpv/`. `build.rs` copies
it next to the built executable. `vendor/mpv/` is git-ignored.

## Features

- Floating control bar over the video that fades after 2.5 s without mouse
  movement (the cursor hides too)
- Seek bar with time-on-hover and drag-to-seek (fast keyframe seeks while you
  drag, an exact seek when you let go)
- Volume slider; each scroll-wheel notch over the video changes the volume by
  5% (up to 130%, with the boost above 100% shown in red)
- On-screen notifications for volume, mute, seeking, speed, track and delay
  changes: a pill with an icon, a label, a level meter and the value
- Loop the current file (L) and mirror the video horizontally (H)
- YouTube-style settings menu: audio track (with codec details) and audio
  delay, subtitles (track, external file, visibility, size, delay), a
  playback-speed picker with a slider and presets, and loop and flip switches
- Playlist sidebar on the left. Open or drop several files to queue them; drop a subtitle
  file onto a playing video to load it
- Settings pane on the right (Ctrl+,), laid out like IINA's: resume, window fitting,
  recent files, hardware decoding, starting volume, preferred audio and
  subtitle languages, subtitle auto-loading and size, seek step, scroll-wheel
  action, controls auto-hide delay, and a keyboard shortcut list. Saved to
  `settings.txt` in the data folder
- About tab with the version and a GitHub update check. It reads releases from
  the `repository` field in Cargo.toml (commented out until the repo is public)
  and uses the system `curl`
- Welcome screen with recent files
- Resumes each file where you left off (mpv's watch-later)
- Resizes the window to the video's aspect ratio when a file opens
- Plays phone videos upright (applies rotation metadata)
- Subtitles move up while the controls are showing, so the bar doesn't hide them

## Keyboard

| Key                | Action                         |
| ------------------ | ------------------------------ |
| Space / K          | Play / pause                   |
| ← / →              | Seek 5 s                       |
| Shift+← / Shift+→  | Seek 30 s                      |
| ↑ / ↓              | Volume                         |
| M                  | Mute                           |
| F / Enter          | Fullscreen                     |
| Esc                | Close panel / leave fullscreen |
| [ / ] / Backspace  | Slower / faster / normal speed |
| J / A              | Next subtitle / audio track    |
| V                  | Show / hide subtitles          |
| L                  | Loop the current file          |
| H                  | Flip the video horizontally    |
| Z / X              | Subtitle delay −/+ 0.1 s       |
| , / .              | Step one frame back / forward  |
| PageUp / PageDown  | Previous / next file           |
| P / T              | Playlist / settings panel      |
| S                  | Screenshot (to Desktop)        |
| Ctrl+O (⌘O)        | Open files                     |
| Ctrl+, (⌘,)        | Settings pane                  |
| Ctrl+Q (⌘Q)        | Quit                           |

## How it works

```
mpv core ──(update callback)──▶ video thread ──▶ BGRA frame ──▶ GPUI img()
    │                              mpv software renderer,
    └──(wakeup callback)──▶ UI thread drains events ──▶ PlayerState ──▶ render
```

- `src/mpv/`: bindings to the parts of the libmpv client and render APIs that
  Inari uses, resolved at runtime with `libloading`.
- `src/video.rs`: a dedicated thread that renders frames with mpv's software
  renderer, sized to the on-screen video area (never upscaled). Only the
  newest frame is kept, so a slow UI drops frames instead of queueing them.
- `src/player.rs`: the player model. It mirrors the observed mpv properties
  and has no GPUI dependency.
- `src/ui/`: the GPUI window, controls, panels and key bindings.

### Known limitations

- **Software rendering.** mpv converts every frame to BGRA on the CPU and
  GPUI uploads it as a new texture. That's fine up to about 1080p60 (roughly a
  third of one core in a debug build at 1080p30), but 4K and HDR need GPU
  texture sharing with GPUI's renderer (D3D11, Metal or Vulkan). That's the
  biggest next step.
- **Window position.** GPUI 0.2 can resize a window but not move it, so
  fitting the window to the video can only shrink it to stay on screen. It
  can't recenter it.
- **Accessibility.** GPUI doesn't expose an accessibility tree yet, so screen
  readers can't see the controls.

## App icon

`assets/icon/` holds the icon's SVG source and pre-rendered PNGs and Windows
`.ico`. `build.rs` embeds the `.ico` into the executable.

## Releasing

```powershell
./scripts/release.ps1
```

This builds in release mode and writes `dist/inari-<version>-windows-x64.zip`
containing `inari.exe`, `libmpv-2.dll` and this README, and prints its
SHA-256. The version comes from `Cargo.toml`, and libmpv must be in
`vendor/mpv/`. Attach the zip to a GitHub release tagged `v<version>`; the
About tab's update check compares that tag with the running version.

## License

Inari is free software, licensed under the
[GNU General Public License v3.0](LICENSE) or (at your option) any later
version. Release builds bundle libmpv, which is itself GPL-licensed when built
with its default options.
