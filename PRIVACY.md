# Privacy Policy for Rustify

Last updated: 2026-12-22

Rustify is a desktop live wallpaper application for Windows 10 and 11. This policy explains what data Rustify accesses, stores, and sends.

## Data Collection

Rustify does **not** collect, track, sell, or transmit telemetry, analytics, crash reports, advertising identifiers, or personal information to the developer.

## Local Data Stored on Your Device

All settings, caches, and imported wallpapers stay locally on your computer:

- **Settings:** `%APPDATA%\Rustify\settings.json` (display preferences, quality preset, audio settings, playlists, per-app rules, and optional user-entered API keys for third-party wallpaper providers).
- **App Data:** `%LOCALAPPDATA%\Rustify\` (logs, cached thumbnails, shader cache, WebView2 profile data, and wallpapers downloaded or imported by you).

You can delete this data at any time by closing Rustify and removing those folders.

## Network Requests

Rustify only makes outbound HTTPS requests when you actively use online features:

- **Third-party wallpaper catalogs** (when opened in the Discover tab): Wallhaven (`wallhaven.cc`), NASA (`images-api.nasa.gov`, `images-assets.nasa.gov`), Wikimedia Commons (`commons.wikimedia.org`, `upload.wikimedia.org`), Pexels (`api.pexels.com`, `videos.pexels.com`, `images.pexels.com`, if you supply your own API key), and Pixabay (`pixabay.com`, `cdn.pixabay.com`, if you supply your own API key).
- **Public Workshop catalog browsing** (when opened in Discover): `steamcommunity.com`.
- **Direct URL imports** (when you paste a URL in Import from Link): the HTTPS host you entered.
- **YouTube embedded playback** (when you import a YouTube URL): streams directly from `youtube-nocookie.com` / `youtube.com` using YouTube's official IFrame Player API, and fetches the public preview thumbnail from `i.ytimg.com`.

Those third-party services operate under their own privacy policies and terms of service.

## Local System Access

To function as a live wallpaper engine on Windows, Rustify uses:

- **Desktop window embedding and monitor topology** to render wallpapers behind desktop icons across displays.
- **Foreground window state and power status** to automatically pause wallpapers under fullscreen apps, maximized windows, battery saver, or battery power.
- **Optional audio capture (WASAPI loopback)** strictly in memory to drive audio-reactive wallpapers. Audio is never recorded, stored, or transmitted.
- **Optional media session metadata (Windows SMTC)** strictly locally to display currently playing track info inside media-reactive wallpapers.

## Changes to This Policy

Updates to this policy will be posted at this repository's `PRIVACY.md` file with an updated date.

## Contact

For privacy questions or requests, open an issue at https://github.com/jeetron1x/Rustify/issues.
