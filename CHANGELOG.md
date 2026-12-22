# Changelog

All notable changes to Rustify will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- GitHub Actions CI workflow (`.github/workflows/ci.yml`) running `rustfmt`, `cargo check`, `cargo test`, and `clippy` on Windows.
- `CHANGELOG.md` to track release history.

## [0.1.0] - 2026-12-21

### Added
- Initial public release of Rustify, a lightweight Windows 10/11 live wallpaper engine written in Rust (derivative of `frame-rust`).
- Hardware-accelerated video and image wallpaper playback via dynamically loaded `libmpv-2.dll` with WebView2 fallback.
- Support for 2D/3D scenes (`.pkg`, `.tex`, `.mdl`), native Live2D Cubism 3/4/5 models, sandboxed Web wallpapers, and `.exe` application wallpapers.
- Multi-source Discover tab (Wallhaven, NASA Live, Wikimedia Commons, optional Pexels 4K & Pixabay 4K, free catalog, and local workshop scanning).
- Import from direct HTTPS media URLs, YouTube embed URLs, and local/archive files (`.zip`, `.7z`).
- Multi-monitor layouts (`Per-Display`, `Clone`, `Span`), audio controls, playlists, hotkeys, system tray integration, and custom rust-orange/gold dark theme.
- Windows installer (`.msi`), portable `.zip`, MSIX manifest, packaging script, and privacy policy for Microsoft Store distribution.
