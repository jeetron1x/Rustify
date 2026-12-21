# Microsoft Store Submission Guide for Rustify

This guide walks through submitting Rustify as an **MSIX** package to the Microsoft Store. Using MSIX lets Microsoft Store sign your package automatically after certification (avoiding Windows SmartScreen warnings).

## 1. Create a Free Microsoft Store Developer Account

1. Go to https://storedeveloper.microsoft.com and select **Individual developer (free)** (no credit card or registration fee).
2. Verify your identity with a government-issued ID and a selfie.
3. Open **Partner Center** > **Apps and games** > **New product** > **MSIX or PWA app**.
4. Reserve your app name (for example, `Rustify`).

## 2. Copy Your Product Identity

In Partner Center, open **Product management** > **Product identity** and copy these three exact values:

- `Package/Identity/Name`
- `Package/Identity/Publisher` (starts with `CN=...`)
- `Package/Properties/PublisherDisplayName`

## 3. Build the MSIX Package

Install the Windows SDK if `makeappx.exe` is not already available:

```powershell
winget install Microsoft.WindowsSDK.10.0.26100
```

Then run:

```powershell
.\scripts\build-msix.ps1 `
  -Version "0.1.0.0" `
  -IdentityName "<Package/Identity/Name>" `
  -Publisher "<Package/Identity/Publisher>" `
  -PublisherDisplayName "<Package/Properties/PublisherDisplayName>"
```

This creates `dist\rustify-0.1.0.0-x64.msix` containing `rustify.exe`, `bin\rustify-tools.exe`, `bin\libmpv-2.dll`, `WebView2Loader.dll` (for GNU builds), Store tile PNG assets generated from `crates\ui\assets\logo.png`, `AppxManifest.xml`, and all license/notice files.

*(You do not need to buy a code-signing certificate for Store uploads — Microsoft re-signs the MSIX during certification.)*

## 4. Fill Out the Store Submission

1. **Pricing and availability:** Choose **Free** or a one-time price (Microsoft takes 15% on non-game apps using Microsoft billing, or 0% if using your own third-party payment system).
2. **Privacy policy URL:** Use the public raw/GitHub URL for [`PRIVACY.md`](../PRIVACY.md):
   `https://github.com/jeetron1x/Rustify/blob/main/PRIVACY.md`
3. **Age rating:** Complete the IARC questionnaire (select no user-generated sharing/chat hosted by Rustify; note external web links/embeds exist).
4. **Store listings:** Add a concise description, 16:9 screenshots of Installed, Discover, Displays, and Settings, and upload `crates\ui\assets\logo.png` as the store icon.
5. **Restricted capability justification (`runFullTrust`):** Explain clearly in **Notes for certification**:
   > Rustify is a Win32 desktop live wallpaper engine written in Rust that embeds animated wallpapers behind Windows desktop icons (`Progman`/`WorkerW`), manages per-monitor isolated worker processes via a Win32 Job Object, and monitors fullscreen/maximized window states for automatic pausing.
6. **Packages:** Upload `dist\rustify-0.1.0.0-x64.msix` and click **Submit to the Store**.

## 5. Pre-Submission Compliance Checklist

- Keep `LICENSE-MIT`, `LICENSE-APACHE`, `THIRD_PARTY_NOTICES.txt`, and `NOTICE.md` in the package (handled by `build-msix.ps1`).
- Keep `libmpv-2.dll` dynamically linked (LGPL-2.1) and verify the LGPL notice in `THIRD_PARTY_NOTICES.txt`.
- Do not bundle third-party installers, Wallpaper Engine stock assets/shaders, or copyrighted wallpapers.
- Verify no personal account details, API keys, or test credentials are included in settings or source.
- Before charging money for a build that accesses third-party APIs (Wallhaven, Pexels, Pixabay, YouTube embeds), double-check each provider's commercial/API terms.
- Note on autostart: packaged MSIX apps can also use a `windows.startupTask` extension in `AppxManifest.xml` instead of Task Scheduler if you want native Microsoft Store Startup Apps toggle integration.
