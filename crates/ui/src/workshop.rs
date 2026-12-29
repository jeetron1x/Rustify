//! Native Windows `WinHttp` Steam Workshop client (AppID `431960`) and automatic
//! Workshop folder download watcher.
//!
//! Fetches public Wallpaper Engine Workshop listings from `steamcommunity.com` without
//! requiring an API key or Valve's proprietary Steamworks SDK, opens items in the user's
//! own Steam client (`steam://openurl/https://steamcommunity.com/sharedfiles/filedetails/?id=<id>`)
//! for 1-click legal subscription, and watches `steamapps/workshop/content/431960` so newly
//! downloaded wallpapers appear automatically in `Installed`.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpReadData,
    WinHttpReceiveResponse, WinHttpSendRequest,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::PCWSTR;

const STEAM_HOST: &str = "steamcommunity.com";
const WE_APP_ID: u32 = 431_960;

/// Query parameters for browsing Wallpaper Engine Steam Workshop items.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkshopQuery {
    /// Sort mode: `"trend"`, `"toprated"`, `"mostrecent"`, or `"totaluniquesubscribers"`.
    #[serde(default = "default_sort")]
    pub sort: String,
    /// Optional search query text.
    #[serde(default)]
    pub search: String,
    /// Optional Wallpaper type tag (`"Scene"`, `"Video"`, `"Web"`, `"Application"`, or `""`).
    #[serde(default)]
    pub wallpaper_type: String,
    /// Age rating tag (`"Everyone"`, `"Questionable"`, `"Mature"`, or `"All"`).
    #[serde(default = "default_rating")]
    pub age_rating: String,
    /// Additional Steam Workshop required tags (e.g. resolution, genre, `Audio Responsive`, `Approved`).
    #[serde(default)]
    pub required_tags: Vec<String>,
    /// When `true`, excludes items tagged `Anime` via Steam's `excludedtags[]` query parameter.
    #[serde(default)]
    pub hide_anime: bool,
    /// 1-based page number.
    #[serde(default = "default_page")]
    pub page: u32,
}

fn default_sort() -> String {
    "trend".to_string()
}

fn default_rating() -> String {
    "Everyone".to_string()
}

fn default_page() -> u32 {
    1
}

/// One parsed Wallpaper Engine Steam Workshop catalog entry.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkshopItem {
    /// Steam Workshop `publishedfileid`.
    pub id: String,
    /// Display title.
    pub title: String,
    /// Short description snippet.
    pub description: String,
    /// High-resolution 16:9 Steam CDN thumbnail URL.
    pub preview_url: String,
    /// Compressed/installed file size in bytes (when reported).
    pub file_size_bytes: u64,
    /// Current subscriber count.
    pub subscriptions: u64,
    /// Detected wallpaper type tag (`Scene`, `Video`, `Web`, `Application`).
    pub wallpaper_type: String,
    /// Detected resolution tag (e.g. `3840 x 2160`), if present.
    pub resolution: Option<String>,
    /// Cleaned display tags.
    pub tags: Vec<String>,
    /// `true` if this Workshop ID is already installed in the local library.
    pub installed: bool,
}

/// Page result sent from the background fetch thread to `rustify-ui`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkshopPageResult {
    /// Echoed query parameters.
    pub query: WorkshopQuery,
    /// Current 1-based page number.
    pub page: u32,
    /// Total pages available.
    pub total_pages: u32,
    /// Total matching items on Steam Workshop.
    pub total_count: u64,
    /// Parsed items for this page.
    pub items: Vec<WorkshopItem>,
    /// Error message if the fetch failed.
    pub error: Option<String>,
}

/// RAII wrapper around a WinHTTP `HINTERNET` (`*mut c_void`) handle.
struct OwnedWinHttp(*mut c_void);

impl OwnedWinHttp {
    fn new(ptr: *mut c_void) -> Option<Self> {
        if ptr.is_null() { None } else { Some(Self(ptr)) }
    }
}

impl Drop for OwnedWinHttp {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was returned by a `WinHttpOpen*`/`WinHttpConnect` call and owned here.
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// Builds the Steam Community Workshop browse request path for `query`.
#[must_use]
pub fn build_workshop_request_path(query: &WorkshopQuery) -> String {
    let sort = match query.sort.as_str() {
        "toprated" | "mostrecent" | "totaluniquesubscribers" | "trend" => query.sort.as_str(),
        _ => "trend",
    };
    let page = query.page.clamp(1, 1000);
    let mut path = format!(
        "/workshop/browse/?appid={WE_APP_ID}&browsesort={sort}&section=readytouseitems&actualsort={sort}&p={page}&numperpage=30"
    );
    if sort == "trend" {
        path.push_str("&days=7");
    }
    let trimmed = query.search.trim();
    if !trimmed.is_empty() {
        path.push_str("&searchtext=");
        path.push_str(&percent_encode(trimmed));
    }
    let wp_type = query.wallpaper_type.trim();
    if !wp_type.is_empty() && !wp_type.eq_ignore_ascii_case("all") {
        path.push_str("&requiredtags%5B%5D=");
        path.push_str(&percent_encode(wp_type));
    }
    let rating = query.age_rating.trim();
    if !rating.is_empty() && !rating.eq_ignore_ascii_case("all") {
        path.push_str("&requiredtags%5B%5D=");
        path.push_str(&percent_encode(rating));
    }
    for tag in &query.required_tags {
        let t = tag.trim();
        if !t.is_empty() && !(query.hide_anime && t.eq_ignore_ascii_case("anime")) {
            path.push_str("&requiredtags%5B%5D=");
            path.push_str(&percent_encode(t));
        }
    }
    if query.hide_anime {
        path.push_str("&excludedtags%5B%5D=Anime");
    }
    path
}

/// Fetches and parses a page of public Steam Workshop Wallpaper Engine entries via Windows `WinHttp`.
pub fn fetch_workshop_page(
    query: &WorkshopQuery,
    installed_ids: &BTreeSet<String>,
) -> WorkshopPageResult {
    let req_path = build_workshop_request_path(query);
    match winhttp_https_get(STEAM_HOST, &req_path) {
        Ok(html) => match parse_workshop_html(&html, query, installed_ids) {
            Ok(res) => res,
            Err(err) => WorkshopPageResult {
                query: query.clone(),
                page: query.page.max(1),
                total_pages: 1,
                total_count: 0,
                items: Vec::new(),
                error: Some(err),
            },
        },
        Err(err) => WorkshopPageResult {
            query: query.clone(),
            page: query.page.max(1),
            total_pages: 1,
            total_count: 0,
            items: Vec::new(),
            error: Some(err),
        },
    }
}

/// Launches a validated `steam://` or `https://` URI using Win32 `ShellExecuteW` so the
/// target application (Steam client or default browser) activates cleanly in the foreground.
pub fn open_external_uri(uri: &str) -> Result<(), String> {
    let trimmed = uri.trim();
    if !(trimmed.starts_with("steam://") || trimmed.starts_with("https://")) {
        return Err(format!("refusing unsupported URI scheme `{trimmed}`"));
    }
    let verb = encode_wide("open");
    let target = encode_wide(trimmed);
    // SAFETY: Valid NUL-terminated UTF-16 strings passed to `ShellExecuteW`.
    let code = unsafe {
        ShellExecuteW(
            None,
            PCWSTR::from_raw(verb.as_ptr()),
            PCWSTR::from_raw(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
        .0 as isize
    };
    if code <= 32 {
        return Err(format!(
            "ShellExecuteW failed for `{trimmed}` (code={code})"
        ));
    }
    Ok(())
}

/// Builds the `steam://` URI that opens a Workshop item page in the Steam desktop client's
/// built-in browser, where the Subscribe button works with the signed-in Steam account.
#[must_use]
pub fn steam_client_item_uri(workshop_id: &str) -> String {
    format!("steam://openurl/https://steamcommunity.com/sharedfiles/filedetails/?id={workshop_id}")
}

/// Opens a Steam Workshop item directly in the user's installed Steam client via `steam://` URI
/// so WE owners can legally subscribe & download it with one click.
pub fn open_in_steam_client(workshop_id: &str) -> Result<(), String> {
    if !workshop_id.chars().all(|c| c.is_ascii_digit()) || workshop_id.is_empty() {
        return Err(format!("invalid Steam Workshop ID `{workshop_id}`"));
    }
    open_external_uri(&steam_client_item_uri(workshop_id))
}

/// Opens a Steam Workshop item page in the user's default web browser (`steamcommunity.com`).
pub fn open_in_browser(workshop_id: &str) -> Result<(), String> {
    if !workshop_id.chars().all(|c| c.is_ascii_digit()) || workshop_id.is_empty() {
        return Err(format!("invalid Steam Workshop ID `{workshop_id}`"));
    }
    open_external_uri(&format!(
        "https://steamcommunity.com/sharedfiles/filedetails/?id={workshop_id}"
    ))
}

/// Lightweight snapshot watcher for `steamapps/workshop/content/431960`,
/// `steamapps/workshop/downloads/431960`, and `steamapps/workshop/appworkshop_431960.acf` so
/// newly subscribed Steam Workshop items report subscription/download state and automatically
/// appear in `Installed` without manual Refresh.
#[derive(Debug, Default)]
pub struct WorkshopFolderWatcher {
    root: Option<PathBuf>,
    downloads_root: Option<PathBuf>,
    acf_path: Option<PathBuf>,
    last_acf_stamp: Option<(u64, std::time::SystemTime)>,
    known_ready_ids: BTreeSet<String>,
    known_downloading_ids: BTreeSet<String>,
    known_subscribed_ids: BTreeSet<String>,
}

impl WorkshopFolderWatcher {
    /// Initializes the watcher from the detected Steam Workshop `431960` directory, if present.
    #[must_use]
    pub fn new(root: Option<PathBuf>) -> Self {
        let workshop_base = root
            .as_ref()
            .and_then(|r| r.parent()) // content
            .and_then(|p| p.parent()) // workshop
            .map(Path::to_path_buf);
        let downloads_root = workshop_base
            .as_ref()
            .map(|ws| ws.join("downloads").join("431960"));
        let acf_path = workshop_base
            .as_ref()
            .map(|ws| ws.join("appworkshop_431960.acf"));
        let mut w = Self {
            root,
            downloads_root,
            acf_path,
            last_acf_stamp: None,
            known_ready_ids: BTreeSet::new(),
            known_downloading_ids: BTreeSet::new(),
            known_subscribed_ids: BTreeSet::new(),
        };
        w.known_ready_ids = w.scan_ready_ids();
        w.known_downloading_ids = w.scan_downloading_ids();
        w.last_acf_stamp = w.acf_file_stamp();
        w.known_subscribed_ids = w.scan_subscribed_ids();
        w
    }

    fn acf_file_stamp(&self) -> Option<(u64, std::time::SystemTime)> {
        let meta = fs::metadata(self.acf_path.as_ref()?).ok()?;
        Some((meta.len(), meta.modified().ok()?))
    }

    /// Detects newly subscribed Steam Workshop IDs written to `appworkshop_431960.acf` even
    /// before Steam finishes downloading their payload into `content/431960`.
    pub fn poll_newly_subscribed(&mut self) -> Vec<String> {
        let stamp = self.acf_file_stamp();
        if stamp.is_some() && stamp == self.last_acf_stamp {
            return Vec::new();
        }
        self.last_acf_stamp = stamp;
        let current = self.scan_subscribed_ids();
        if current == self.known_subscribed_ids {
            return Vec::new();
        }
        let added: Vec<String> = current
            .difference(&self.known_subscribed_ids)
            .filter(|id| !self.known_ready_ids.contains(*id))
            .cloned()
            .collect();
        self.known_subscribed_ids = current;
        added
    }

    fn scan_subscribed_ids(&self) -> BTreeSet<String> {
        let Some(ref acf) = self.acf_path else {
            return BTreeSet::new();
        };
        let Ok(text) = fs::read_to_string(acf) else {
            return BTreeSet::new();
        };
        // `WorkshopItemDetails` lists active subscriptions. `WorkshopItemsInstalled` keeps
        // stale entries for items that were unsubscribed long ago, so using it would hide a
        // new subscription to an item that was installed before.
        if let Some(active) = vdf_section_child_ids(&text, "WorkshopItemDetails") {
            return active;
        }
        let ready = self.scan_ready_ids();
        vdf_section_child_ids(&text, "WorkshopItemsInstalled")
            .map(|ids| ids.intersection(&ready).cloned().collect())
            .unwrap_or_default()
    }

    /// Root `steamapps/workshop/content/431960` directory watched by this instance.
    #[must_use]
    pub fn root_path(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// Returns `true` when `workshop_id` has a downloaded content folder with `project.json`.
    #[must_use]
    pub fn is_ready(&self, workshop_id: &str) -> bool {
        self.scan_ready_ids().contains(workshop_id)
    }

    /// Returns `true` while `workshop_id` has an in-progress download staging folder.
    #[must_use]
    pub fn is_downloading(&self, workshop_id: &str) -> bool {
        self.scan_downloading_ids().contains(workshop_id)
    }

    /// Returns `true` when Steam's `appworkshop_431960.acf` lists `workshop_id` as an active
    /// subscription (`WorkshopItemDetails`).
    #[must_use]
    pub fn is_subscribed(&self, workshop_id: &str) -> bool {
        self.scan_subscribed_ids().contains(workshop_id)
    }

    /// Detects newly started Steam Workshop downloads in `steamapps/workshop/downloads/431960`.
    pub fn poll_downloading(&mut self) -> Vec<String> {
        let current = self.scan_downloading_ids();
        if current == self.known_downloading_ids {
            return Vec::new();
        }
        let started: Vec<String> = current
            .difference(&self.known_downloading_ids)
            .cloned()
            .collect();
        self.known_downloading_ids = current;
        started
    }

    fn scan_downloading_ids(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let Some(ref root) = self.downloads_root else {
            return out;
        };
        let Ok(entries) = fs::read_dir(root) else {
            return out;
        };
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str()
                && !name.is_empty()
                && name.chars().all(|c| c.is_ascii_digit())
            {
                out.insert(name.to_string());
            }
        }
        out
    }

    /// Re-scans the Workshop directory and returns any newly completed Workshop item IDs
    /// (folders that now contain `project.json`) or `None` if nothing changed.
    pub fn poll_changes(&mut self) -> Option<Vec<String>> {
        let current = self.scan_ready_ids();
        if current == self.known_ready_ids {
            return None;
        }
        let added: Vec<String> = current.difference(&self.known_ready_ids).cloned().collect();
        self.known_ready_ids = current;
        Some(added)
    }

    fn scan_ready_ids(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let Some(ref root) = self.root else {
            return out;
        };
        let Ok(entries) = fs::read_dir(root) else {
            return out;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir()
                && path.join("project.json").is_file()
                && let Some(name) = path.file_name().and_then(|n| n.to_str())
            {
                out.insert(name.to_string());
            }
        }
        out
    }
}

fn winhttp_https_get(host: &str, path: &str) -> Result<String, String> {
    let ua = encode_wide(concat!(
        "Rustify/",
        env!("CARGO_PKG_VERSION"),
        " (Windows NT 10.0; Win64; x64)"
    ));
    let host_w = encode_wide(host);
    let verb_w = encode_wide("GET");
    let path_w = encode_wide(path);

    // SAFETY: Standard WinHTTP session -> connection -> HTTPS request lifecycle wrapped in RAII guards.
    let session = OwnedWinHttp::new(unsafe {
        WinHttpOpen(
            PCWSTR::from_raw(ua.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    })
    .ok_or_else(|| "WinHttpOpen failed".to_string())?;

    // SAFETY: `session.0` is a valid WinHTTP session handle and `host_w` is NUL-terminated UTF-16.
    let connect = OwnedWinHttp::new(unsafe {
        WinHttpConnect(session.0, PCWSTR::from_raw(host_w.as_ptr()), 443, 0)
    })
    .ok_or_else(|| format!("WinHttpConnect({host}) failed"))?;

    // SAFETY: `connect.0` is a valid WinHTTP connection handle; using HTTPS (`WINHTTP_FLAG_SECURE`).
    let request = OwnedWinHttp::new(unsafe {
        WinHttpOpenRequest(
            connect.0,
            PCWSTR::from_raw(verb_w.as_ptr()),
            PCWSTR::from_raw(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    })
    .ok_or_else(|| "WinHttpOpenRequest failed".to_string())?;

    // SAFETY: Sending an empty-body HTTPS GET request on our valid `request.0` handle.
    unsafe { WinHttpSendRequest(request.0, None, None, 0, 0, 0) }
        .map_err(|e| format!("Failed to reach Steam Workshop: {e}"))?;

    // SAFETY: Waiting for response headers on our sent request handle.
    unsafe { WinHttpReceiveResponse(request.0, std::ptr::null_mut()) }
        .map_err(|e| format!("Steam Workshop response error: {e}"))?;

    let mut body: Vec<u8> = Vec::with_capacity(128 * 1024);
    const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;

    loop {
        let mut avail: u32 = 0;
        // SAFETY: Querying available buffered response bytes into local `avail`.
        unsafe { WinHttpQueryDataAvailable(request.0, &mut avail) }
            .map_err(|e| format!("WinHttpQueryDataAvailable failed: {e}"))?;
        if avail == 0 {
            break;
        }
        let to_read = (avail as usize).min(64 * 1024);
        if body.len() + to_read > MAX_BODY_BYTES {
            break;
        }
        let start = body.len();
        body.resize(start + to_read, 0);
        let mut read_now: u32 = 0;
        // SAFETY: `body[start..]` has length `to_read` writable bytes.
        unsafe {
            WinHttpReadData(
                request.0,
                body[start..].as_mut_ptr().cast(),
                to_read as u32,
                &mut read_now,
            )
        }
        .map_err(|e| format!("WinHttpReadData failed: {e}"))?;
        body.truncate(start + read_now as usize);
        if read_now == 0 {
            break;
        }
    }

    Ok(String::from_utf8_lossy(&body).into_owned())
}

/// Parses Steam Workshop's embedded SSR JSON object (`{"eresult":1,...,"results":[...]}`).
pub fn parse_workshop_html(
    html: &str,
    query: &WorkshopQuery,
    installed_ids: &BTreeSet<String>,
) -> Result<WorkshopPageResult, String> {
    let json_val = extract_ssr_results_json(html)
        .ok_or_else(|| "Steam Workshop listing format was not found in response".to_string())?;

    let page = json_val
        .get("current_page")
        .and_then(Value::as_u64)
        .unwrap_or(query.page.max(1) as u64) as u32;
    let total_pages = json_val
        .get("total_pages")
        .and_then(Value::as_u64)
        .unwrap_or(1) as u32;
    let total_count = json_val
        .get("total_count")
        .and_then(Value::as_u64)
        .unwrap_or(0);

    let results = json_val
        .get("results")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let mut items = Vec::with_capacity(results.len());
    for entry in results {
        let Some(id) = entry.get("publishedfileid").and_then(Value::as_str) else {
            continue;
        };
        let title = entry
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Untitled")
            .trim()
            .to_string();
        let description = entry
            .get("short_description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let raw_preview = entry
            .get("preview_url")
            .and_then(Value::as_str)
            .unwrap_or("");
        let preview_url = if raw_preview.is_empty() {
            String::new()
        } else if raw_preview.contains('?') {
            raw_preview.to_string()
        } else {
            format!(
                "{raw_preview}?imw=512&imh=288&ima=fit&impolicy=Letterbox&imcolor=%23000000&letterbox=false"
            )
        };
        let file_size_bytes = entry
            .get("file_size")
            .and_then(|v| {
                v.as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
            })
            .unwrap_or(0);
        let subscriptions = entry
            .get("subscriptions")
            .and_then(Value::as_u64)
            .unwrap_or(0);

        let mut tags = Vec::new();
        let mut wallpaper_type = "Scene".to_string();
        let mut resolution = None;

        if let Some(arr) = entry.get("tags").and_then(Value::as_array) {
            for t in arr {
                let name = t
                    .get("display_name")
                    .or_else(|| t.get("tag"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if name.is_empty() {
                    continue;
                }
                match name {
                    "Scene" | "Video" | "Web" | "Application" => {
                        wallpaper_type = name.to_string();
                    }
                    r if r.contains(" x ") || r.contains("4K") || r.contains("Dual") => {
                        resolution = Some(r.to_string());
                    }
                    "Wallpaper" => {}
                    other => tags.push(other.to_string()),
                }
            }
        }

        if query.hide_anime && tags.iter().any(|t| t.eq_ignore_ascii_case("anime")) {
            continue;
        }

        items.push(WorkshopItem {
            id: id.to_string(),
            title,
            description,
            preview_url,
            file_size_bytes,
            subscriptions,
            wallpaper_type,
            resolution,
            tags,
            installed: installed_ids.contains(id),
        });
    }

    Ok(WorkshopPageResult {
        query: query.clone(),
        page,
        total_pages,
        total_count,
        items,
        error: None,
    })
}

/// Extracts the balanced JSON object containing `"eresult":1` and `"results":[...]`
/// from either raw JSON or backslash-escaped SSR string data in Steam HTML.
fn extract_ssr_results_json(html: &str) -> Option<Value> {
    // 1. Check escaped SSR JSON inside Steam's React hydration payload (`\"eresult\":1`).
    if let Some(marker) = html.find(r#"{\"eresult\":1,"#) {
        let slice = &html[marker..];
        let mut raw = String::with_capacity(64 * 1024);
        let mut chars = slice.chars().peekable();
        let mut depth: i32 = 0;
        let mut in_str = false;

        while let Some(c) = chars.next() {
            // Unescape one JS-string layer (`\"` -> `"`, `\\` -> `\`).
            let ch = if c == '\\' {
                match chars.peek().copied() {
                    Some('"') => {
                        chars.next();
                        '"'
                    }
                    Some('\\') => {
                        chars.next();
                        '\\'
                    }
                    Some('/') => {
                        chars.next();
                        '/'
                    }
                    _ => c,
                }
            } else {
                c
            };

            raw.push(ch);
            if ch == '"' {
                // Count trailing backslashes before this quote inside `raw` (excluding `ch` itself).
                let bs = raw[..raw.len() - 1]
                    .chars()
                    .rev()
                    .take_while(|&x| x == '\\')
                    .count();
                if bs % 2 == 0 {
                    in_str = !in_str;
                }
            } else if !in_str {
                if ch == '{' {
                    depth += 1;
                } else if ch == '}' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
            }
            if raw.len() > 1_500_000 {
                break;
            }
        }
        if let Ok(v) = serde_json::from_str::<Value>(&raw)
            && v.get("results").is_some()
        {
            return Some(v);
        }
    }

    // 2. Fallback: unescaped JSON (`{"eresult":1,`).
    if let Some(marker) = html.find(r#"{"eresult":1,"#) {
        let slice = &html[marker..];
        let mut depth: i32 = 0;
        let mut in_str = false;
        let mut escaped = false;
        let mut end = 0;
        for (i, ch) in slice.char_indices() {
            if in_str {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    in_str = false;
                }
            } else {
                match ch {
                    '"' => in_str = true,
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            end = i + 1;
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }
        if end > 0
            && let Ok(v) = serde_json::from_str::<Value>(&slice[..end])
            && v.get("results").is_some()
        {
            return Some(v);
        }
    }

    None
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push_str("%20"),
            other => {
                out.push_str(&format!("%{other:02X}"));
            }
        }
    }
    out
}

fn encode_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Resolves the default Steam Workshop `431960` root directory if Steam WE is detected.
/// The directory itself may not exist yet (no Workshop item downloaded so far), but returning
/// the path lets the watcher detect content and subscriptions as soon as Steam creates them.
#[must_use]
pub fn detect_workshop_dir(we_assets_override: Option<&Path>) -> Option<PathBuf> {
    if let Some(paths) = rustify_scene::auto_detect_wallpaper_engine_paths() {
        return Some(paths.workshop_dir);
    }
    if let Some(assets) = we_assets_override {
        // Check sibling Steam workshop path (`.../steamapps/common/wallpaper_engine/assets` -> `.../steamapps/workshop/content/431960`).
        let parsed = assets
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .map(|steamapps| {
                (
                    steamapps.to_path_buf(),
                    steamapps.join("workshop").join("content").join("431960"),
                )
            });
        if let Some((steamapps, c)) = parsed
            && steamapps.is_dir()
        {
            return Some(c);
        }
    }
    None
}

/// Token in a Valve VDF text file.
#[derive(Debug, Clone, PartialEq, Eq)]
enum VdfToken {
    Str(String),
    Open,
    Close,
}

fn tokenize_vdf(text: &str) -> Vec<VdfToken> {
    let mut tokens = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                let mut buf = String::new();
                while let Some(inner) = chars.next() {
                    match inner {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some('"') => buf.push('"'),
                            Some('\\') => buf.push('\\'),
                            Some('n') => buf.push('\n'),
                            Some('t') => buf.push('\t'),
                            Some(other) => {
                                buf.push('\\');
                                buf.push(other);
                            }
                            None => break,
                        },
                        other => buf.push(other),
                    }
                }
                tokens.push(VdfToken::Str(buf));
            }
            '{' => tokens.push(VdfToken::Open),
            '}' => tokens.push(VdfToken::Close),
            _ => {}
        }
    }
    tokens
}

/// Returns the direct numeric child block keys of `section`, or `None` when the section is absent.
fn vdf_section_child_ids(text: &str, section: &str) -> Option<BTreeSet<String>> {
    let tokens = tokenize_vdf(text);
    let mut i = 0;
    while i + 1 < tokens.len() {
        if let VdfToken::Str(name) = &tokens[i]
            && name.eq_ignore_ascii_case(section)
            && matches!(tokens.get(i + 1), Some(VdfToken::Open))
        {
            let mut out = BTreeSet::new();
            let mut depth = 0usize;
            let mut j = i + 1;
            while j < tokens.len() {
                match &tokens[j] {
                    VdfToken::Open => depth += 1,
                    VdfToken::Close => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            break;
                        }
                    }
                    VdfToken::Str(key)
                        if depth == 1 && matches!(tokens.get(j + 1), Some(VdfToken::Open)) =>
                    {
                        if !key.is_empty() && key.chars().all(|c| c.is_ascii_digit()) {
                            out.insert(key.clone());
                        }
                    }
                    VdfToken::Str(_) => {}
                }
                j += 1;
            }
            return Some(out);
        }
        i += 1;
    }
    None
}

fn vdf_value(text: &str, key: &str) -> Option<String> {
    let tokens = tokenize_vdf(text);
    for i in 0..tokens.len().saturating_sub(1) {
        if let VdfToken::Str(k) = &tokens[i]
            && k.eq_ignore_ascii_case(key)
            && let VdfToken::Str(v) = &tokens[i + 1]
        {
            return Some(v.clone());
        }
    }
    None
}

/// SteamID64 base value for individual Steam accounts.
const STEAM_ID64_BASE: u64 = 76_561_197_960_265_728;

#[cfg(windows)]
fn read_hkcu_string(subkey: &str, value_name: &str) -> Option<String> {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::PCWSTR;

    let subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let value_w: Vec<u16> = value_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut byte_len: u32 = 0;
    // SAFETY: NUL-terminated UTF-16 strings; `pvdata` is null so only the byte size is queried.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            PCWSTR(value_w.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut byte_len),
        )
    };
    if status != ERROR_SUCCESS || byte_len < 2 {
        return None;
    }
    let mut buf: Vec<u16> = vec![0u16; (byte_len as usize).div_ceil(2)];
    let mut actual_bytes = (buf.len() * 2) as u32;
    // SAFETY: `buf` has room for `actual_bytes` bytes written by `RegGetValueW`.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            PCWSTR(value_w.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut actual_bytes),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let s = String::from_utf16_lossy(&buf[..nul]).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

#[cfg(not(windows))]
fn read_hkcu_string(_subkey: &str, _value_name: &str) -> Option<String> {
    None
}

#[cfg(windows)]
fn read_hkcu_dword(subkey: &str, value_name: &str) -> Option<u32> {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::PCWSTR;

    let subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let value_w: Vec<u16> = value_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut value: u32 = 0;
    let mut byte_len = std::mem::size_of::<u32>() as u32;
    // SAFETY: `subkey_w` and `value_w` are NUL-terminated UTF-16 strings and `value` is a u32.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            PCWSTR(value_w.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut byte_len),
        )
    };
    (status == ERROR_SUCCESS).then_some(value)
}

#[cfg(not(windows))]
fn read_hkcu_dword(_subkey: &str, _value_name: &str) -> Option<u32> {
    None
}

/// Parses `config/loginusers.vdf` into `SteamID64 -> (AccountName, PersonaName)`.
fn parse_loginusers(text: &str) -> BTreeMap<String, (Option<String>, Option<String>)> {
    let tokens = tokenize_vdf(text);
    let mut out = BTreeMap::new();
    let mut i = 0;
    while i + 1 < tokens.len() {
        let VdfToken::Str(key) = &tokens[i] else {
            i += 1;
            continue;
        };
        if key.len() != 17
            || !key.chars().all(|c| c.is_ascii_digit())
            || !matches!(tokens.get(i + 1), Some(VdfToken::Open))
        {
            i += 1;
            continue;
        }
        let mut account = None;
        let mut persona = None;
        let mut depth = 0usize;
        let mut j = i + 1;
        while j < tokens.len() {
            match &tokens[j] {
                VdfToken::Open => depth += 1,
                VdfToken::Close => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                VdfToken::Str(k) if depth == 1 => {
                    if let Some(VdfToken::Str(v)) = tokens.get(j + 1) {
                        if k.eq_ignore_ascii_case("AccountName") {
                            account = Some(v.clone());
                            j += 1;
                        } else if k.eq_ignore_ascii_case("PersonaName") {
                            persona = Some(v.clone());
                            j += 1;
                        }
                    }
                }
                VdfToken::Str(_) => {}
            }
            j += 1;
        }
        out.insert(key.clone(), (account, persona));
        i = j + 1;
    }
    out
}

fn loginuser_label(
    users: &BTreeMap<String, (Option<String>, Option<String>)>,
    steamid64: u64,
) -> Option<String> {
    let (account, persona) = users.get(&steamid64.to_string())?;
    let account = account.as_deref().filter(|s| !s.is_empty());
    let persona = persona.as_deref().filter(|s| !s.is_empty());
    match (persona, account) {
        (Some(persona), Some(account)) => Some(format!("{persona} ({account})")),
        (Some(persona), None) => Some(persona.to_string()),
        (None, Some(account)) => Some(account.to_string()),
        (None, None) => None,
    }
}

fn find_appmanifest_431960(steam_root: &Path) -> Option<PathBuf> {
    if let Some(paths) = rustify_scene::auto_detect_wallpaper_engine_paths() {
        let candidate = paths
            .library_root
            .join("steamapps")
            .join("appmanifest_431960.acf");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let fallback = steam_root.join("steamapps").join("appmanifest_431960.acf");
    fallback.is_file().then_some(fallback)
}

/// Returns a user-facing warning when Steam is signed in to a different account than the one
/// that installed Wallpaper Engine on this PC. Steam only downloads Workshop items (`431960`)
/// for the Steam account that owns the app.
#[must_use]
pub fn steam_account_ownership_warning() -> Option<String> {
    let active_user = read_hkcu_dword(r"Software\Valve\Steam\ActiveProcess", "ActiveUser")?;
    if active_user == 0 {
        return None;
    }
    let steam_root = std::env::var("STEAM_PATH")
        .ok()
        .map(|s| PathBuf::from(s.trim().replace('/', "\\")))
        .filter(|p| p.is_dir())
        .or_else(|| {
            read_hkcu_string(r"Software\Valve\Steam", "SteamPath")
                .map(|s| PathBuf::from(s.replace('/', "\\")))
                .filter(|p| p.is_dir())
        })
        .or_else(|| {
            [
                r"C:\Program Files (x86)\Steam",
                r"C:\Program Files\Steam",
                r"D:\Steam",
            ]
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.is_dir())
        })?;
    let manifest_path = find_appmanifest_431960(&steam_root)?;
    let manifest = fs::read_to_string(manifest_path).ok()?;
    let last_owner = vdf_value(&manifest, "LastOwner")?.parse::<u64>().ok()?;
    if last_owner <= STEAM_ID64_BASE {
        return None;
    }
    let owner_account = last_owner - STEAM_ID64_BASE;
    if owner_account != u64::from(active_user) {
        let users = fs::read_to_string(steam_root.join("config").join("loginusers.vdf"))
            .map(|text| parse_loginusers(&text))
            .unwrap_or_default();
        let active_id = STEAM_ID64_BASE + u64::from(active_user);
        let message = match (
            loginuser_label(&users, active_id),
            loginuser_label(&users, last_owner),
        ) {
            (Some(active), Some(owner)) => format!(
                "Steam is signed in as {active}, but Wallpaper Engine on this PC belongs to {owner}. Steam will not download Workshop items for {active}. In Steam, click the account name in the top-right corner, choose Change Account, sign in as {owner}, then subscribe again."
            ),
            _ => "Steam is signed in to a different account than the one that installed Wallpaper Engine on this PC. Steam only downloads Workshop items for the account that owns Wallpaper Engine. Switch to the owning Steam account, then subscribe again."
                .to_string(),
        };
        return Some(message);
    }
    None
}

/// Optional default Steam account name pre-filled into the interactive terminal.
/// Left empty by default so no personal username is embedded in the repository.
pub const DEFAULT_STEAMCMD_USERNAME: &str = "";

/// Returns `%LOCALAPPDATA%\Rustify\steamcmd`, where Rustify stores local SteamCMD downloads.
#[must_use]
pub fn default_steamcmd_root() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("Rustify").join("steamcmd")
}

/// Returns the expected `%LOCALAPPDATA%\Rustify\steamcmd\steamapps\workshop\content\431960` path.
#[must_use]
pub fn default_steamcmd_workshop_dir() -> PathBuf {
    default_steamcmd_root()
        .join("steamapps")
        .join("workshop")
        .join("content")
        .join("431960")
}

/// Resolves a local `steamcmd.exe` from an explicit override path or standard locations.
#[must_use]
pub fn resolve_steamcmd_path(override_path: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = override_path
        && p.is_file()
        && p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("steamcmd.exe"))
    {
        return Some(p.to_path_buf());
    }
    for candidate in [
        default_steamcmd_root().join("steamcmd.exe"),
        PathBuf::from(r"C:\steamcmd\steamcmd.exe"),
    ] {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Resolves the Steam account currently cached by local SteamCMD (its `config/config.vdf`) so
/// Workshop downloads reuse the session created by the ENTER TOKEN terminal.
#[must_use]
pub fn detect_steamcmd_username(exe: &Path) -> Option<String> {
    let mut candidates = Vec::new();
    if let Some(dir) = exe.parent() {
        candidates.push(dir.join("config").join("config.vdf"));
    }
    let root_cfg = default_steamcmd_root().join("config").join("config.vdf");
    if !candidates.contains(&root_cfg) {
        candidates.push(root_cfg);
    }
    for path in candidates {
        if let Ok(text) = fs::read_to_string(&path) {
            let accounts = parse_steamcmd_accounts(&text);
            if let Some(user) = accounts
                .iter()
                .find(|a| a.eq_ignore_ascii_case(DEFAULT_STEAMCMD_USERNAME))
                .cloned()
                .or_else(|| accounts.last().cloned())
            {
                return Some(user);
            }
        }
    }
    None
}

/// Parses account names from the `Accounts` block of SteamCMD's `config/config.vdf`.
fn parse_steamcmd_accounts(text: &str) -> Vec<String> {
    let tokens = tokenize_vdf(text);
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < tokens.len() {
        if let VdfToken::Str(name) = &tokens[i]
            && name.eq_ignore_ascii_case("Accounts")
            && matches!(tokens.get(i + 1), Some(VdfToken::Open))
        {
            let mut depth = 0usize;
            let mut j = i + 1;
            while j < tokens.len() {
                match &tokens[j] {
                    VdfToken::Open => depth += 1,
                    VdfToken::Close => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            break;
                        }
                    }
                    VdfToken::Str(key)
                        if depth == 1
                            && matches!(tokens.get(j + 1), Some(VdfToken::Open))
                            && validate_steamcmd_username(key).is_ok() =>
                    {
                        out.push(key.clone());
                    }
                    VdfToken::Str(_) => {}
                }
                j += 1;
            }
            return out;
        }
        i += 1;
    }
    out
}

/// Validates a Steam account username for safe SteamCMD CLI invocation (no passwords or injection).
pub fn validate_steamcmd_username(raw: &str) -> Result<String, String> {
    let u = raw.trim();
    if u.is_empty() || u.len() > 64 {
        return Err(
            "Click ENTER TOKEN in Settings → Steam Workshop Sign-In to sign in to SteamCMD first."
                .to_string(),
        );
    }
    if !u
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
    {
        return Err(
            "Steam username may only contain letters, digits, underscores, dots, and hyphens."
                .to_string(),
        );
    }
    Ok(u.to_string())
}

/// Validates a numeric Steam Workshop item ID.
pub fn validate_workshop_id(raw: &str) -> Result<String, String> {
    let id = raw.trim();
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("invalid Steam Workshop ID `{id}`"));
    }
    Ok(id.to_string())
}

/// Opens a visible terminal running Valve's official `steamcmd.exe` so the user can sign in
/// interactively once (entering username, password & Steam Guard token directly into SteamCMD —
/// never stored or handled by Rustify). When `raw_username` is empty, SteamCMD prompts for the
/// account name, password, and token in the terminal.
pub fn launch_steamcmd_login(exe: &Path, raw_username: &str) -> Result<(), String> {
    if !exe.is_file() {
        return Err(format!("steamcmd.exe not found at `{}`", exe.display()));
    }
    let username = if raw_username.trim().is_empty() {
        None
    } else {
        Some(validate_steamcmd_username(raw_username)?)
    };
    let root = default_steamcmd_root();
    let _ = fs::create_dir_all(&root);
    let mut cmd = std::process::Command::new("cmd.exe");
    cmd.args([
        "/K",
        &exe.to_string_lossy(),
        "+force_install_dir",
        &root.to_string_lossy(),
        "+login",
    ]);
    if let Some(username) = username {
        cmd.arg(username);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        cmd.creation_flags(CREATE_NEW_CONSOLE);
    }
    cmd.spawn()
        .map_err(|e| format!("Failed to launch SteamCMD login window: {e}"))?;
    Ok(())
}

/// Launches Valve's official `steamcmd.exe` in a visible console window using the user's cached
/// SteamCMD session to download `workshop_id` into `%LOCALAPPDATA%\Rustify\steamcmd\steamapps\workshop\content\431960\<id>`.
/// Never accepts, stores, or passes a password.
pub fn launch_steamcmd_download(
    exe: &Path,
    raw_username: &str,
    raw_workshop_id: &str,
) -> Result<PathBuf, String> {
    if !exe.is_file() {
        return Err(format!("steamcmd.exe not found at `{}`", exe.display()));
    }
    let username = validate_steamcmd_username(raw_username)?;
    let id = validate_workshop_id(raw_workshop_id)?;
    let root = default_steamcmd_root();
    let _ = fs::create_dir_all(&root);
    let mut cmd = std::process::Command::new(exe);
    cmd.args([
        "+force_install_dir",
        &root.to_string_lossy(),
        "+login",
        &username,
        "+workshop_download_item",
        "431960",
        &id,
        "+quit",
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        cmd.creation_flags(CREATE_NEW_CONSOLE);
    }
    cmd.spawn()
        .map_err(|e| format!("Failed to launch SteamCMD download: {e}"))?;
    Ok(default_steamcmd_workshop_dir().join(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_encoded_workshop_browse_url() {
        let q = WorkshopQuery {
            sort: "trend".into(),
            search: "cyberpunk cat".into(),
            wallpaper_type: "Scene".into(),
            age_rating: "Everyone".into(),
            required_tags: vec!["3840 x 2160".into(), "Anime".into()],
            hide_anime: false,
            page: 2,
        };
        let url = build_workshop_request_path(&q);
        assert!(url.contains("appid=431960"));
        assert!(url.contains("p=2"));
        assert!(url.contains("searchtext=cyberpunk%20cat"));
        assert!(url.contains("requiredtags%5B%5D=Scene"));
        assert!(url.contains("requiredtags%5B%5D=Everyone"));
        assert!(url.contains("requiredtags%5B%5D=Anime"));
        assert!(!url.contains("excludedtags"));

        let q_no_anime = WorkshopQuery {
            hide_anime: true,
            ..q
        };
        let url_no_anime = build_workshop_request_path(&q_no_anime);
        assert!(url_no_anime.contains("excludedtags%5B%5D=Anime"));
        assert!(!url_no_anime.contains("requiredtags%5B%5D=Anime"));
    }

    #[test]
    fn parses_escaped_steam_ssr_workshop_json() {
        let sample = r#"window.__SSR = "{\"eresult\":1,\"current_page\":1,\"total_pages\":50,\"total_count\":1500,\"results\":[{\"publishedfileid\":\"3085606089\",\"title\":\"Stray Feline\",\"short_description\":\"Cat in rain\",\"preview_url\":\"https://images.steamusercontent.com/ugc/1/2/\",\"file_size\":\"41943040\",\"subscriptions\":9500,\"tags\":[{\"tag\":\"Scene\",\"display_name\":\"Scene\"},{\"tag\":\"2560 x 1440\",\"display_name\":\"2560 x 1440\"},{\"tag\":\"Everyone\",\"display_name\":\"Everyone\"}]},{\"publishedfileid\":\"9999999999\",\"title\":\"Anime Test\",\"short_description\":\"Test\",\"preview_url\":\"\",\"file_size\":\"1000\",\"subscriptions\":10,\"tags\":[{\"tag\":\"Scene\",\"display_name\":\"Scene\"},{\"tag\":\"Anime\",\"display_name\":\"Anime\"}]}]}";"#;
        let q = WorkshopQuery {
            sort: "trend".into(),
            search: String::new(),
            wallpaper_type: String::new(),
            age_rating: "Everyone".into(),
            required_tags: Vec::new(),
            hide_anime: true,
            page: 1,
        };
        let mut installed = BTreeSet::new();
        installed.insert("3085606089".to_string());
        let parsed = parse_workshop_html(sample, &q, &installed).unwrap();
        assert_eq!(parsed.total_count, 1500);
        assert_eq!(parsed.items.len(), 1);
        assert_eq!(parsed.items[0].title, "Stray Feline");
        assert_eq!(parsed.items[0].wallpaper_type, "Scene");
        assert_eq!(parsed.items[0].resolution.as_deref(), Some("2560 x 1440"));
        assert!(parsed.items[0].installed);
    }

    #[test]
    fn watcher_detects_newly_subscribed_ids_in_appworkshop_acf() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let base = std::env::temp_dir().join(format!("rustify_ws_acf_{unique}"));
        let content_dir = base.join("content").join("431960");
        let acf_path = base.join("appworkshop_431960.acf");
        fs::create_dir_all(&content_dir).unwrap();
        fs::write(
            &acf_path,
            "\"AppWorkshop\"\n{\n\t\"WorkshopItemDetails\"\n\t{\n\t\t\"1001\"\n\t\t{\n\t\t\t\"manifest\"\t\"1\"\n\t\t}\n\t}\n}\n",
        )
        .unwrap();

        let mut watcher = WorkshopFolderWatcher::new(Some(content_dir));
        assert!(watcher.poll_newly_subscribed().is_empty());

        fs::write(
            &acf_path,
            "\"AppWorkshop\"\n{\n\t\"WorkshopItemDetails\"\n\t{\n\t\t\"1001\"\n\t\t{\n\t\t\t\"manifest\"\t\"1\"\n\t\t}\n\t\t\"2002\"\n\t\t{\n\t\t\t\"manifest\"\t\"2\"\n\t\t}\n\t}\n}\n",
        )
        .unwrap();
        assert_eq!(watcher.poll_newly_subscribed(), vec!["2002".to_string()]);
        assert!(watcher.poll_newly_subscribed().is_empty());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn stale_installed_entry_does_not_hide_new_subscription() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let base = std::env::temp_dir().join(format!("rustify_ws_acf_stale_{unique}"));
        let content_dir = base.join("content").join("431960");
        let acf_path = base.join("appworkshop_431960.acf");
        fs::create_dir_all(&content_dir).unwrap();
        fs::write(
            &acf_path,
            "\"AppWorkshop\"\n{\n\t\"WorkshopItemDetails\"\n\t{\n\t\t\"1001\"\n\t\t{\n\t\t\t\"manifest\"\t\"1\"\n\t\t}\n\t}\n\t\"WorkshopItemsInstalled\"\n\t{\n\t\t\"1001\"\n\t\t{\n\t\t\t\"size\"\t\"1\"\n\t\t}\n\t\t\"2002\"\n\t\t{\n\t\t\t\"size\"\t\"2\"\n\t\t}\n\t}\n}\n",
        )
        .unwrap();

        let mut watcher = WorkshopFolderWatcher::new(Some(content_dir));
        assert!(watcher.is_subscribed("1001"));
        assert!(!watcher.is_subscribed("2002"));
        assert!(watcher.poll_newly_subscribed().is_empty());

        fs::write(
            &acf_path,
            "\"AppWorkshop\"\n{\n\t\"WorkshopItemDetails\"\n\t{\n\t\t\"1001\"\n\t\t{\n\t\t\t\"manifest\"\t\"1\"\n\t\t}\n\t\t\"2002\"\n\t\t{\n\t\t\t\"manifest\"\t\"2\"\n\t\t}\n\t}\n\t\"WorkshopItemsInstalled\"\n\t{\n\t\t\"1001\"\n\t\t{\n\t\t\t\"size\"\t\"1\"\n\t\t}\n\t\t\"2002\"\n\t\t{\n\t\t\t\"size\"\t\"2\"\n\t\t}\n\t}\n}\n",
        )
        .unwrap();
        assert_eq!(watcher.poll_newly_subscribed(), vec!["2002".to_string()]);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn steam_client_uri_opens_workshop_page_in_client_browser() {
        assert_eq!(
            steam_client_item_uri("3858768104"),
            "steam://openurl/https://steamcommunity.com/sharedfiles/filedetails/?id=3858768104"
        );
    }

    #[test]
    fn loginusers_names_active_and_owner_accounts() {
        let sample = "\"users\"\n{\n\t\"76561198000000001\"\n\t{\n\t\t\"AccountName\"\t\t\"active_account\"\n\t\t\"PersonaName\"\t\t\"ActiveUser\"\n\t\t\"MostRecent\"\t\t\"1\"\n\t}\n\t\"76561198000000002\"\n\t{\n\t\t\"AccountName\"\t\t\"owner_account\"\n\t\t\"PersonaName\"\t\t\"OwnerUser\"\n\t}\n}\n";
        let users = parse_loginusers(sample);
        assert_eq!(
            loginuser_label(&users, 76_561_198_000_000_001).as_deref(),
            Some("ActiveUser (active_account)")
        );
        assert_eq!(
            loginuser_label(&users, 76_561_198_000_000_002).as_deref(),
            Some("OwnerUser (owner_account)")
        );
        assert!(loginuser_label(&users, 76_561_197_960_265_728).is_none());
    }

    #[test]
    fn validates_steamcmd_username_and_workshop_id() {
        assert_eq!(
            validate_steamcmd_username("my_account.01").unwrap(),
            "my_account.01"
        );
        assert!(validate_steamcmd_username("").is_err());
        assert!(validate_steamcmd_username("user +quit").is_err());
        assert!(validate_steamcmd_username("user\"bad").is_err());
        assert_eq!(validate_workshop_id("3085606089").unwrap(), "3085606089");
        assert!(validate_workshop_id("3085+quit").is_err());
        assert!(validate_workshop_id("").is_err());
    }

    #[test]
    fn parses_steamcmd_accounts_from_config_vdf() {
        let sample = concat!(
            "\"InstallConfigStore\"\n{\n",
            "\t\"Software\"\n\t{\n\t\t\"Valve\"\n\t\t{\n\t\t\t\"Steam\"\n\t\t\t{\n",
            "\t\t\t\t\"Accounts\"\n\t\t\t\t{\n",
            "\t\t\t\t\t\"my_account.01\"\n\t\t\t\t\t{\n",
            "\t\t\t\t\t\t\"SteamID\"\t\t\"76561198000000001\"\n",
            "\t\t\t\t\t}\n",
            "\t\t\t\t\t\"other-user\"\n\t\t\t\t\t{\n",
            "\t\t\t\t\t\t\"SteamID\"\t\t\"76561198000000002\"\n",
            "\t\t\t\t\t}\n",
            "\t\t\t\t}\n",
            "\t\t\t\t\"ConnectCache\"\n\t\t\t\t{\n\t\t\t\t\t\"abc\"\t\t\"def\"\n\t\t\t\t}\n",
            "\t\t\t}\n\t\t}\n\t}\n}\n"
        );
        assert_eq!(
            parse_steamcmd_accounts(sample),
            vec!["my_account.01".to_string(), "other-user".to_string()]
        );
        assert!(parse_steamcmd_accounts("\"InstallConfigStore\"\n{\n}\n").is_empty());
    }
}
