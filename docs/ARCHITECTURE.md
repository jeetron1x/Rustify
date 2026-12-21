# Rustify Architecture Notes

These notes summarize how the upstream frame-rust engine is organized and what Rustify changes.

## Entry points

| Binary | Source | Purpose |
| --- | --- | --- |
| `rustify.exe` | `crates/ui` | Desktop manager: library, Discover, displays, settings, tray, and worker supervision |
| `rustify-tools.exe` | `crates/tools` | Background wallpaper worker plus diagnostic and rendering CLI |

The manager does not render the wallpaper in its own process. It starts one `rustify-tools run-wallpaper ...` child per display or one shared child for Span mode. A Win32 Job Object owns every child, so closing the manager job also closes all workers.

## Crate map

- **`desktop-host`** — Finds the Explorer desktop window, embeds a borderless child window behind icons, handles Win 10 and Win 11 24H2 layouts, enumerates monitors, tracks fullscreen and maximized apps, and provides the tray icon.
- **`pkg`** — Parses Wallpaper Engine package, texture, and model files. Texture data can stay block-compressed for direct GPU upload.
- **`scene`** — Loads `project.json` and `scene.json`, scans Steam and custom library folders, and persists `settings.json`.
- **`render`** — Owns the `wgpu` device, shader translation, scene passes, particles, 3D rendering, Live2D, and texture upload.
- **`script`** — Runs SceneScript JavaScript in a separate QuickJS context with limits.
- **`audio`** — Captures stereo system audio for spectrum-driven scenes and monitors other apps that play sound.
- **`video`** — Loads `libmpv-2.dll` at runtime and attaches video output to the embedded wallpaper window.
- **`web`** — Hosts HTML and media wallpapers in WebView2, with a compatibility shim for Wallpaper Engine web APIs.
- **`ui`** — Native Win32 window plus an on-demand WebView2 UI. It resolves `rustify-tools.exe`, sends commands over a local IPC channel, and owns settings and playlists.
- **`tools`** — Implements wallpaper playback and headless render, compare, and package inspection commands.

## Runtime flow

1. `rustify.exe` loads `%APPDATA%\Rustify\settings.json`, scans the wallpaper library, and opens the manager window unless `--minimized` is set.
2. The UI sends a JSON command such as `applyWallpaper` to the manager.
3. The manager updates settings and asks `WallpaperSupervisor` to start `rustify-tools.exe run-wallpaper <path>`.
4. The worker copies or reuses the wallpaper, creates the embedded desktop window, starts the correct renderer, and signals a named ready event after the first frame.
5. While switching wallpapers, the old worker stays visible until the new worker signals readiness. It is then retired to avoid a blank desktop gap.
6. The worker polls pause rules. When every display is paused, it stops rendering so the GPU is idle.

## Paths and identifiers

Rustify isolates its state from frame-rust:

- Settings: `%APPDATA%\Rustify\settings.json`
- Local data: `%LOCALAPPDATA%\Rustify\` for logs, shader cache, thumbnails, downloads, catalog items, and WebView data
- UI protocol: `https://rustify.localhost/`
- Web wallpaper protocol: `https://rustifywall.localhost/`
- Media protocol: `https://rustifymedia.localhost/`
- Instance mutex, events, window classes, registry value, and scheduled task use the Rustify name
- Worker binary: `rustify-tools.exe`; manager binary: `rustify.exe`

## Upstream behavior kept

Scene rendering, video scaling and speed, Live2D playback, web wallpaper hosting, app wallpaper embedding, display layouts, playlists, hotkeys, pause rules, and formats support keep the upstream logic.

## Deliberate changes

- Brand names, crate names, binary names, protocol names, icons, installer metadata, and data paths are Rustify-specific.
- Automatic update checks return no update. They do not call the upstream release feed because that would install a frame-rust package.
- Upstream URLs remain in attribution files and user-agent contact strings. They are not update targets.
