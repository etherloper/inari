# Inari

A cross-platform video player in the spirit of [IINA](https://github.com/iina/iina),
built with Rust, [GPUI](https://www.gpui.rs/) for the interface and
[libmpv](https://mpv.io/) for playback.

## Download

| OS      | Download                                                              | libmpv                                                                                                                       |
| ------- | --------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------- |
| Windows | [Installer or portable zip](https://github.com/etherloper/inari/releases/latest) | Included. Or `libmpv-2.dll` from `mpv-dev-x86_64-*.7z` at [mpv-winbuild-cmake](https://github.com/shinchiro/mpv-winbuild-cmake/releases) |
| macOS   | Coming soon                                                           | `libmpv.2.dylib` via `brew install mpv`                                                                                      |
| Linux   | Coming soon                                                           | `libmpv.so.2` from the `libmpv2` or `mpv-libs` package                                                                       |

Inari looks for libmpv next to its executable first, then on the system library
path. The Windows installer (`-setup.exe`) adds Inari to the Start menu and to
"Open with" for video files; the portable zip runs from any folder. Both
already have `libmpv-2.dll` beside `inari.exe`, so you only need to fetch it
yourself when building from source (put it in `vendor/mpv/` and the build
copies it next to the executable).
