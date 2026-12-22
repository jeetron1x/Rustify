<p align="center">
  <img src="crates/ui/assets/logo.png" alt="Rustify logo" width="112" />
</p>

<h1 align="center">Rustify</h1>

<p align="center">
  Lightweight Windows 10 and 11 live wallpaper engine written in Rust. Runs scenes, Live2D models, 4K videos, web pages, and desktop apps behind your desktop icons.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/platform-Windows%2010%20%2F%2011%20(x64)-e56a24.svg" alt="Platform: Windows 10/11 x64" />
  <img src="https://img.shields.io/badge/rust-edition%202024-ddc26a.svg" alt="Rust Edition 2024" />
  <img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-4a443f.svg" alt="License: MIT OR Apache-2.0" />
  <a href="https://github.com/jeetron1x/Rustify/actions/workflows/ci.yml"><img src="https://github.com/jeetron1x/Rustify/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
</p>

---

## Overview

Rustify is a lightweight, rebranded derivative of the open-source [frame-rust](https://github.com/aliumutidiz/frame-rust) engine (MIT OR Apache-2.0). It features its own logo-matched rust-orange and gold dark theme, isolated per-display worker processes, per-user data folders, and expanded media importing and quality controls.

## Features

### Wallpaper Formats
- **Video and Image Wallpapers**: Hardware-accelerated playback for `MP4`, `MKV`, `WebM`, `MOV`, `AVI`, `OGV`, `GIF`, `PNG`, `JPG`, `JPEG`, and `WebP` via dynamically loaded `libmpv-2.dll` (D3D11VA zero-copy with `gpu-next` + `d3d11-flip`), with a built-in WebView2 fallback when `libmpv-2.dll` is absent.
- **2D and 3D Scenes**: Parses `.pkg`, `.tex` (LZ4 / BC1-BC3 / TEXS), and `.mdl` assets with multi-pass effects, particles, skeletal puppet warp, 3D models, sandboxed `rquickjs` SceneScript, WASAPI stereo audio reactivity, and Windows SMTC media integration. Requires a local Wallpaper Engine install for stock shaders and scene assets.
- **Native Live2D**: Built-in Rust Cubism 3/4/5 renderer (`.model3.json` / `.moc3`) supporting clipping masks, physics, breathing, eye blink, idle animations, cursor tracking, click hit-areas, and drag-and-drop `.zip` / `.7z` import.
- **Web Wallpapers (HTML/JS/WebGL)**: Sandboxed low-memory WebView2 host with Wallpaper Engine Web API compatibility, FPS capping, audio reactivity hooks, and memory-saving suspension while paused.
- **Application Wallpapers (`.exe`)**: Embeds Windows applications behind desktop icons and cleans them up reliably on exit using a Win32 Job Object.

### Quality, Smoothness, and Efficiency
- **Quality-Aware Video Pipeline**: Scales `libmpv` filtering, debanding, dithering, buffering, and motion pacing to the active preset (`Low`, `Medium`, `High`, `Ultra`):
  - `Low`: bilinear scaling, 8 MiB buffer, minimal power draw.
  - `Medium`: `spline36` luma / `mitchell` downscale, 16 MiB buffer.
  - `High`: `spline36` luma and chroma, 1-pass debanding, auto dithering, 32 MiB buffer.
  - `Ultra`: `ewa_lanczossharp` / `ewa_lanczos`, 2-pass debanding, auto dithering, `display-resample` + `oversample` interpolation, 64 MiB buffer for smooth 4K60 loops.
- **Low Resource Footprint**: Prefers the integrated GPU by default (`LowPower`), supports optional high-performance GPU selection, reuses GPU render targets, caches translated WGSL shaders on disk, and destroys the WebView2 manager window when closed to the system tray.
- **Automatic Pause Policy**: Per-monitor or global automatic pausing for fullscreen applications, maximized windows, Windows Battery Saver, battery power, and lock screen.
- **Per-Application Rules**: Configure `Pause`, `KeepRunning`, or `Mute` rules per foreground `.exe`.

### Discovery, Sources, and Import
- **Multi-Source Discover Tab**:
  - **Wallhaven**: Keyless 4K/8K/ultrawide static wallpaper browsing with resolution, sorting, and filter controls.
  - **NASA Live**: Keyless public-domain HD Earth and space MP4 loops.
  - **Wikimedia Commons**: Keyless CC0 / Public Domain / CC-BY video loops and timelapses.
  - **Pexels 4K & Pixabay 4K**: Optional 4K looping video search using your own free API keys in Settings.
  - **Free Catalog**: Built-in zero-dependency starter wallpapers.
  - **Local Workshop Scanning**: Automatically detects existing local non-scene wallpapers (`Video`, `Web`, `Image`, `Application`) even without Wallpaper Engine installed, and offers **Extract Copy** to save standalone copies under `%LOCALAPPDATA%\Rustify\downloads\`.
- **Import from Link (`+ Import` menu & Discover)**:
  - **Direct HTTPS Media URLs**: Downloads `.mp4`, `.webm`, `.mkv`, `.mov`, `.avi`, `.ogv`, `.gif`, `.png`, `.jpg`, `.jpeg`, and `.webp` files up to 500 MB directly into `%LOCALAPPDATA%\Rustify\downloads\` for offline playback and automatic reload on startup.
  - **YouTube Embed URLs**: Creates a lightweight, low-RAM WebView2 wallpaper backed by YouTube's official `youtube-nocookie.com` IFrame Player API with seamless pre-EOF looping, display-resolution-aware quality requests, offline cached thumbnail fallback, and live mute/unmute and volume controls.
- **Local & Archive Import**: Drag-and-drop or browse for local files, folders, `.zip`, and `.7z` archives (with Zip-Slip traversal protection and size caps).
- **Persistent Startup Restore**: Imported and applied wallpapers persist to `%APPDATA%\Rustify\settings.json` and automatically reload when Rustify restarts or launches with Windows.

### Multi-Monitor, Audio, and Desktop Controls
- **Multi-Monitor Layouts**: `Per-Display`, `Clone`, and `Span` modes with mixed-DPI support and an isolated worker process per display.
- **Audio Controls**: Top-bar mute/unmute toggle with live icon state, global master volume, per-wallpaper mute and volume overrides, mute-when-another-app-plays-audio, and per-app mute rules.
- **Playlists and Hotkeys**: Favorites, custom named playlists, timed auto-rotation with shuffle, and global hotkeys (`Ctrl+Alt+P` pause/resume, `Ctrl+Alt+M` mute/unmute, `Ctrl+Alt+N` next wallpaper).
- **System Tray and Auto-Start**: Close-to-tray background operation and optional minimized start with Windows.
- **Display Framing**: Per-wallpaper alignment (`Cover`, `Contain`, `Stretch`, `Center`) and `0.25x-2.0x` playback speed.
- **Custom Theme**: Rust-orange (`#e56a24`) and gold (`#ddc26a`) dark Fluent-style interface matched to the Rustify gear logo.

## Requirements

- Windows 10 or 11 (x64)
- Microsoft Edge WebView2 Runtime (preinstalled on Windows 11; install from Microsoft if missing on Windows 10)
- `libmpv-2.dll` for hardware-decoded video playback (bundled in both release packages)

## Installation

Download the latest release from the [Rustify Releases page](https://github.com/jeetron1x/Rustify/releases/tag/v0.1.0).
Token: KGARD2023

### Option 1: Windows Installer (Recommended)

1. Download `rustify-v0.1.0-win64-setup.msi` from the `v0.1.0` release.
2. Double-click the `.msi` file to launch the setup wizard.
   - If Windows SmartScreen appears because the installer is unsigned, click **More info** and then **Run anyway**.
3. Follow the prompts to complete installation.
4. Launch **Rustify** from the Start Menu or desktop shortcut.

### Option 2: Portable ZIP

1. Download `rustify-v0.1.0-win64-portable.zip` from the `v0.1.0` release.
2. Extract the entire archive into a permanent folder (for example, `C:\Tools\Rustify\`).
   - Keep `rustify.exe`, `WebView2Loader.dll`, and the `bin\` folder (`rustify-tools.exe`, `libmpv-2.dll`, `WebView2Loader.dll`) together.
3. Run `rustify.exe`.

### Verify Download Checksums (Optional)

Download `SHA256SUMS.txt` from the release page and verify in PowerShell:

```powershell
Get-FileHash .\rustify-v0.1.0-win64-setup.msi -Algorithm SHA256
Get-FileHash .\rustify-v0.1.0-win64-portable.zip -Algorithm SHA256
```

Compare the output hashes with the entries in `SHA256SUMS.txt`.

### Updating and Uninstalling

- **Update**: Run a newer `.msi` installer over the existing installation, or replace the extracted portable folder contents. Your settings and downloaded wallpapers under `%APPDATA%\Rustify\` and `%LOCALAPPDATA%\Rustify\` are preserved.
- **Uninstall (MSI)**: Open **Windows Settings -> Apps -> Installed apps**, find **Rustify**, and select **Uninstall**.
- **Uninstall (Portable)**: Close Rustify from the system tray and delete the extracted folder.
- **Remove user data (optional)**: Delete `%APPDATA%\Rustify\` and `%LOCALAPPDATA%\Rustify\`.

## Building from Source

Additional requirements when compiling yourself:

- Rust stable toolchain (edition 2024)
- C/C++ build toolchain (MSVC Build Tools, or MinGW-w64 with `stable-x86_64-pc-windows-gnu`)

```powershell
cargo build --release -p rustify-ui -p rustify-tools
```

With MinGW-w64 / GNU toolchain:

```powershell
$env:PATH = "$env:USERPROFILE\.cargo\bin;<mingw-bin>;$env:PATH"
$env:RUSTUP_TOOLCHAIN = "stable-x86_64-pc-windows-gnu"
cargo build --release -p rustify-ui -p rustify-tools
```

Outputs:
- `target\release\rustify.exe` - Desktop wallpaper manager
- `target\release\rustify-tools.exe` - Isolated wallpaper worker and diagnostic CLI

For GNU portable builds, copy `WebView2Loader.dll` from `target\release\build\webview2-com-sys\*\out\x64\WebView2Loader.dll` beside `rustify.exe` and `rustify-tools.exe`.

### Packaging (MSI and Portable ZIP)

```powershell
.\scripts\build-release.ps1 -Tag v0.1.0
```

Produces `dist\rustify-v0.1.0-win64-setup.msi`, `dist\rustify-v0.1.0-win64-portable.zip`, and `dist\SHA256SUMS.txt`.

## CLI Examples

```powershell
.\target\release\rustify-tools.exe list-library
.\target\release\rustify-tools.exe run-wallpaper <id-or-path> --fps 60 --save
.\target\release\rustify-tools.exe run-live2d path\to\Model.model3.json --fps 60
.\target\release\rustify-tools.exe render-scene <scene-dir> --out tests\output\cand.png --size 1920x1080
.\target\release\rustify-tools.exe render-live2d <model3-or-dir> --out tests\output\live2d.png
.\target\release\rustify-tools.exe pkg-extract scene.pkg out_dir
.\target\release\rustify-tools.exe tex-to-png material.tex out_dir
.\target\release\rustify-tools.exe shader-audit
```

Run `rustify.exe --help` for manager flags (`--minimized`, `--devtools`, `--no-resume`, `--seconds N`, `--config <path>`).

## Data Locations

- Settings: `%APPDATA%\Rustify\settings.json`
- Logs, cache, thumbnails, and downloads: `%LOCALAPPDATA%\Rustify\`
- Rustify uses isolated paths and protocol identifiers and does not share settings or running instances with frame-rust.

## Workspace Layout

| Crate | Responsibility |
| --- | --- |
| `crates/desktop-host` | Win32 desktop embedding, monitor topology, pause policy, tray |
| `crates/pkg` | `.pkg`, `.tex`, and `.mdl` asset parsers |
| `crates/scene` | Project and scene models, library scanner, settings persistence |
| `crates/render` | `wgpu` DX12 renderer, GLSL-to-WGSL translation, particles, 3D, Live2D |
| `crates/script` | Sandboxed `rquickjs` SceneScript runtime |
| `crates/audio` | WASAPI stereo FFT audio reactivity, media monitoring, playback |
| `crates/video` | Dynamic `libmpv-2.dll` wrapper with quality profiles |
| `crates/web` | WebView2 web and media wallpaper host |
| `crates/ui` | Rustify desktop manager UI, sources, URL importer, supervisor |
| `crates/tools` | `rustify-tools.exe` wallpaper worker and CLI |

See [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) for architecture notes and runtime flow.

## Automatic Updates

Automatic update checks are disabled in this build because Rustify does not point to an external release feed.

## License and Attribution

Rustify is a modified derivative of [frame-rust](https://github.com/aliumutidiz/frame-rust) and is distributed under the same dual license: `MIT OR Apache-2.0`. See [`LICENSE-MIT`](LICENSE-MIT), [`LICENSE-APACHE`](LICENSE-APACHE), [`THIRD_PARTY_NOTICES.txt`](THIRD_PARTY_NOTICES.txt), and [`NOTICE.md`](NOTICE.md).

Rustify is not affiliated with, endorsed by, or associated with Wallpaper Engine, Steam, Valve Corporation, YouTube, or Live2D Inc.
