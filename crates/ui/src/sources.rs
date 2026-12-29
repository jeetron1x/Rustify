//! Keyless, legal, free external wallpaper source clients powered by native Windows `WinHttp`:
//!
//! 1. **Wallhaven** (`wallhaven.cc/api/v1`) — SFW 4K/8K/Ultrawide static wallpapers (keyless).
//! 2. **NASA Live Loops** (`images-api.nasa.gov`) — Public Domain HD space/Earth/ISS MP4 video loops.
//! 3. **Wikimedia Commons Loops** (`commons.wikimedia.org/w/api.php`) — CC0 / Public Domain / CC-BY
//!    looped videos & timelapses with automatic author and license attribution.
//!
//! Downloads are stored cleanly under `%LOCALAPPDATA%\Rustify\downloads\<source>-<id>\` with a
//! valid `project.json` + `preview.jpg` so they behave identically to installed wallpapers.

use std::collections::BTreeSet;
use std::ffi::c_void;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY,
    WINHTTP_FLAG_SECURE, WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS,
    WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
};
use windows::core::PCWSTR;

const USER_AGENT: &str = concat!(
    "Rustify/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/aliumutidiz/frame-rust)"
);
const MAX_JSON_BYTES: usize = 8 * 1024 * 1024;
const MAX_WALLPAPER_DOWNLOAD_BYTES: usize = 500 * 1024 * 1024;

/// Query parameters for browsing a keyless external wallpaper provider.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSourceQuery {
    /// Provider slug: `"wallhaven"`, `"nasa"`, or `"wikimedia"`.
    pub source: String,
    /// Optional search keyword.
    #[serde(default)]
    pub search: String,
    /// Optional sort mode (used by Wallhaven: `"toplist"`, `"views"`, `"favorites"`, `"date_added"`, `"random"`).
    #[serde(default)]
    pub sort: String,
    /// Optional minimum resolution filter (e.g. `"1920x1080"`, `"2560x1440"`, `"3840x2160"`).
    #[serde(default)]
    pub resolution: String,
    /// When `true`, hides the Anime category on Wallhaven.
    #[serde(default)]
    pub hide_anime: bool,
    /// 1-based page number.
    #[serde(default = "default_page")]
    pub page: u32,
}

fn default_page() -> u32 {
    1
}

/// One wallpaper entry returned by an external free provider.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalWallpaperItem {
    /// Stable provider-scoped ID (e.g. `"wh:9dp318"`, `"nasa:GSFC_20171208_Archive_e001435"`, `"wm:a1b2c3d4"`).
    pub id: String,
    /// Provider slug (`"wallhaven"`, `"nasa"`, `"wikimedia"`).
    pub source: String,
    /// Display title.
    pub title: String,
    /// Human-readable description or metadata summary.
    pub description: String,
    /// Thumbnail preview URL.
    pub preview_url: String,
    /// Direct download URL (or NASA asset manifest URL resolved on download).
    pub download_url: String,
    /// Canonical attribution/source page URL.
    pub source_url: String,
    /// Creator / agency credit.
    pub author: String,
    /// Content license label (e.g. `"Public Domain (NASA)"`, `"CC0"`, `"Wallhaven Artist"`).
    pub license: String,
    /// `"Video"` or `"Image"`.
    pub wallpaper_type: String,
    /// Resolution string (e.g. `"3840 x 2160"`), if reported.
    pub resolution: Option<String>,
    /// File size in bytes when known (`0` if unknown).
    pub file_size_bytes: u64,
    /// Display tags.
    pub tags: Vec<String>,
    /// `true` if already downloaded into the local library.
    pub installed: bool,
}

/// Live chunked download progress event pushed to `rustify-ui` while fetching an external wallpaper.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalDownloadProgress {
    /// External wallpaper item ID (e.g. `"wh-21j38m"`).
    pub id: String,
    /// Stage identifier: `"connecting"`, `"downloading"`, or `"saving"`.
    pub stage: String,
    /// Completion percentage (`0..=100`).
    pub percent: u8,
    /// Bytes downloaded so far.
    pub downloaded_bytes: u64,
    /// Expected total bytes when reported by `Content-Length` (`0` if unknown).
    pub total_bytes: u64,
    /// Human-readable status text.
    pub message: String,
}

/// Page response pushed back to `rustify-ui` after a background fetch.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSourcePageResult {
    /// Provider slug (`"wallhaven"`, `"nasa"`, `"wikimedia"`).
    pub source: String,
    /// Current 1-based page.
    pub page: u32,
    /// Estimated total pages.
    pub total_pages: u32,
    /// Total matching items (if reported).
    pub total_count: u64,
    /// Items on this page.
    pub items: Vec<ExternalWallpaperItem>,
    /// Optional error message if the request failed.
    pub error: Option<String>,
}

/// Base directory storing wallpapers downloaded from free keyless external sources.
#[must_use]
pub fn external_downloads_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("Rustify").join("downloads")
}

/// Fetches one page from the requested external free wallpaper provider (keyless defaults).
#[must_use]
pub fn fetch_external_source_page(
    query: &ExternalSourceQuery,
    installed_ids: &BTreeSet<String>,
) -> ExternalSourcePageResult {
    fetch_external_source_page_with_keys(query, installed_ids, None, None)
}

/// Fetches one page from any supported free provider, passing optional user-supplied
/// API keys for Pexels and Pixabay 4K video search.
#[must_use]
pub fn fetch_external_source_page_with_keys(
    query: &ExternalSourceQuery,
    installed_ids: &BTreeSet<String>,
    pexels_api_key: Option<&str>,
    pixabay_api_key: Option<&str>,
) -> ExternalSourcePageResult {
    let page = query.page.max(1);
    let source = query.source.trim().to_ascii_lowercase();
    let res = match source.as_str() {
        "wallhaven" => fetch_wallhaven_page(query, installed_ids),
        "nasa" => fetch_nasa_page(query, installed_ids),
        "wikimedia" => fetch_wikimedia_page(query, installed_ids),
        "pexels" => fetch_pexels_page(query, installed_ids, pexels_api_key),
        "pixabay" => fetch_pixabay_page(query, installed_ids, pixabay_api_key),
        other => Err(format!("Unsupported external source `{other}`")),
    };

    match res {
        Ok(ok) => ok,
        Err(err) => ExternalSourcePageResult {
            source,
            page,
            total_pages: 1,
            total_count: 0,
            items: Vec::new(),
            error: Some(err),
        },
    }
}

/// Downloads an external free wallpaper into `%LOCALAPPDATA%\Rustify\downloads\<slug>\`,
/// generating a valid `project.json` + local `preview.jpg`, and returns the installed folder path.
pub fn download_external_wallpaper(item: &ExternalWallpaperItem) -> Result<PathBuf, String> {
    download_external_wallpaper_with_progress(item, |_| {})
}

/// Same as [`download_external_wallpaper`], streaming live byte-level progress callbacks for UI animation.
pub fn download_external_wallpaper_with_progress<F>(
    item: &ExternalWallpaperItem,
    mut on_progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(ExternalDownloadProgress),
{
    let slug = sanitize_folder_slug(&item.id);
    if slug.is_empty() {
        return Err("Invalid external wallpaper identifier".to_string());
    }
    let dir = external_downloads_dir().join(&slug);
    fs::create_dir_all(&dir)
        .map_err(|e| format!("Failed to create download folder `{}`: {e}", dir.display()))?;

    on_progress(ExternalDownloadProgress {
        id: item.id.clone(),
        stage: "connecting".to_string(),
        percent: 0,
        downloaded_bytes: 0,
        total_bytes: item.file_size_bytes,
        message: if item.source == "nasa" {
            "Resolving NASA HD video stream…".to_string()
        } else {
            "Connecting to media server…".to_string()
        },
    });

    let media_url = if item.source == "nasa" {
        resolve_nasa_mp4_url(&item.download_url)?
    } else {
        item.download_url.clone()
    };

    validate_allowed_download_url(&media_url)?;
    let ext = infer_media_extension(&media_url, &item.wallpaper_type);
    let media_filename = format!("wallpaper.{ext}");
    let media_path = dir.join(&media_filename);

    if !media_path.is_file() {
        let tmp_path = dir.join(format!("{media_filename}.tmp"));
        let item_id = item.id.clone();
        let fallback_total = item.file_size_bytes;
        let mut last_emit = Instant::now();
        let mut last_pct: u8 = 255;
        download_url_to_file_with_progress(
            &media_url,
            &tmp_path,
            MAX_WALLPAPER_DOWNLOAD_BYTES,
            |downloaded, header_total| {
                let total = if header_total > 0 {
                    header_total
                } else {
                    fallback_total
                };
                let pct = downloaded
                    .saturating_mul(100)
                    .checked_div(total)
                    .map_or(0, |p| p.min(99) as u8);
                if last_pct == 255
                    || pct >= last_pct.saturating_add(2)
                    || last_emit.elapsed().as_millis() >= 60
                {
                    last_pct = pct;
                    last_emit = Instant::now();
                    on_progress(ExternalDownloadProgress {
                        id: item_id.clone(),
                        stage: "downloading".to_string(),
                        percent: pct,
                        downloaded_bytes: downloaded,
                        total_bytes: total,
                        message: "Downloading wallpaper…".to_string(),
                    });
                }
            },
        )?;
        if media_path.exists() {
            let _ = fs::remove_file(&media_path);
        }
        fs::rename(&tmp_path, &media_path).map_err(|e| format!("Failed to save download: {e}"))?;
    }

    on_progress(ExternalDownloadProgress {
        id: item.id.clone(),
        stage: "saving".to_string(),
        percent: 100,
        downloaded_bytes: item.file_size_bytes,
        total_bytes: item.file_size_bytes,
        message: "Finalizing & launching wallpaper…".to_string(),
    });

    // Save a local preview image so the Installed grid renders offline and instantaneously.
    let preview_name = if !item.preview_url.is_empty()
        && validate_allowed_download_url(&item.preview_url).is_ok()
    {
        let p_ext = infer_image_extension(&item.preview_url);
        let p_name = format!("preview.{p_ext}");
        let p_path = dir.join(&p_name);
        if !p_path.is_file() {
            let tmp = dir.join(format!("{p_name}.tmp"));
            if download_url_to_file(&item.preview_url, &tmp, 16 * 1024 * 1024).is_ok() {
                let _ = fs::rename(&tmp, &p_path);
            } else {
                let _ = fs::remove_file(&tmp);
            }
        }
        if p_path.is_file() {
            Some(p_name)
        } else if item.wallpaper_type.eq_ignore_ascii_case("Image") {
            Some(media_filename.clone())
        } else {
            None
        }
    } else if item.wallpaper_type.eq_ignore_ascii_case("Image") {
        Some(media_filename.clone())
    } else {
        None
    };

    let mut desc_parts = Vec::new();
    if !item.description.trim().is_empty() {
        desc_parts.push(item.description.trim().to_string());
    }
    if !item.author.trim().is_empty() {
        desc_parts.push(format!("Credit: {}", item.author.trim()));
    }
    if !item.license.trim().is_empty() {
        desc_parts.push(format!("License: {}", item.license.trim()));
    }
    if !item.source_url.trim().is_empty() {
        desc_parts.push(format!("Source: {}", item.source_url.trim()));
    }

    let project_json = serde_json::json!({
        "title": item.title,
        "type": "video",
        "file": media_filename,
        "preview": preview_name,
        "description": desc_parts.join(" · "),
        "contentrating": "Everyone",
        "tags": item.tags,
        "workshopid": item.id,
    });
    let pretty = serde_json::to_string_pretty(&project_json)
        .map_err(|e| format!("Failed to encode project.json: {e}"))?;
    fs::write(dir.join("project.json"), pretty)
        .map_err(|e| format!("Failed to write project.json: {e}"))?;

    Ok(dir)
}

// ── Provider 1: Wallhaven API v1 (Keyless SFW) ───────────────────────────────

fn fetch_wallhaven_page(
    query: &ExternalSourceQuery,
    installed_ids: &BTreeSet<String>,
) -> Result<ExternalSourcePageResult, String> {
    let page = query.page.max(1);
    let categories = if query.hide_anime { "101" } else { "111" };
    let sorting = match query.sort.as_str() {
        "views" | "favorites" | "date_added" | "random" | "relevance" => query.sort.as_str(),
        _ => "toplist",
    };

    let mut path =
        format!("/api/v1/search?categories={categories}&purity=100&sorting={sorting}&page={page}");
    if sorting == "toplist" {
        path.push_str("&topRange=1M");
    }
    if !query.search.trim().is_empty() {
        path.push_str("&q=");
        path.push_str(&url_encode_component(query.search.trim()));
    }
    if !query.resolution.trim().is_empty() {
        let res = query.resolution.replace(' ', "");
        path.push_str("&atleast=");
        path.push_str(&url_encode_component(&res));
    }

    let body = http_get_bytes("wallhaven.cc", &path, MAX_JSON_BYTES)?;
    let root: Value = serde_json::from_slice(&body)
        .map_err(|e| format!("Invalid Wallhaven JSON response: {e}"))?;
    parse_wallhaven_response(&root, page, installed_ids)
}

fn parse_wallhaven_response(
    root: &Value,
    fallback_page: u32,
    installed_ids: &BTreeSet<String>,
) -> Result<ExternalSourcePageResult, String> {
    let data = root
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| "Wallhaven response missing `data` array".to_string())?;
    let meta = root.get("meta");
    let page = meta
        .and_then(|m| m.get("current_page"))
        .and_then(Value::as_u64)
        .map_or(fallback_page, |n| n as u32);
    let total_pages = meta
        .and_then(|m| m.get("last_page"))
        .and_then(Value::as_u64)
        .map_or(1, |n| (n as u32).max(1));
    let total_count = meta
        .and_then(|m| m.get("total"))
        .and_then(Value::as_u64)
        .unwrap_or(data.len() as u64);

    let mut items = Vec::with_capacity(data.len());
    for entry in data {
        let Some(raw_id) = entry.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Some(download_url) = entry.get("path").and_then(Value::as_str) else {
            continue;
        };
        let preview_url = entry
            .get("thumbs")
            .and_then(|t| t.get("large").or_else(|| t.get("original")))
            .and_then(Value::as_str)
            .unwrap_or(download_url)
            .to_string();
        let resolution = entry
            .get("resolution")
            .and_then(Value::as_str)
            .map(|r| r.replace('x', " x "));
        let category = entry
            .get("category")
            .and_then(Value::as_str)
            .unwrap_or("general");
        let cat_label = capitalize(category);
        let views = entry.get("views").and_then(Value::as_u64).unwrap_or(0);
        let favs = entry.get("favorites").and_then(Value::as_u64).unwrap_or(0);
        let file_size_bytes = entry.get("file_size").and_then(Value::as_u64).unwrap_or(0);
        let source_url = entry
            .get("url")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("https://wallhaven.cc/w/{raw_id}"));
        let id = format!("wh-{raw_id}");
        let res_tag = resolution.clone().unwrap_or_else(|| "HD".to_string());
        let title = format!("Wallhaven {raw_id} ({res_tag})");

        items.push(ExternalWallpaperItem {
            installed: installed_ids.contains(&id),
            id,
            source: "wallhaven".to_string(),
            title,
            description: format!(
                "{cat_label} wallpaper on Wallhaven · {views} views · {favs} favorites."
            ),
            preview_url,
            download_url: download_url.to_string(),
            source_url,
            author: "Wallhaven Community".to_string(),
            license: "Personal Use (Wallhaven)".to_string(),
            wallpaper_type: "Image".to_string(),
            resolution,
            file_size_bytes,
            tags: vec!["Wallhaven".to_string(), cat_label],
        });
    }

    Ok(ExternalSourcePageResult {
        source: "wallhaven".to_string(),
        page,
        total_pages,
        total_count,
        items,
        error: None,
    })
}

// ── Provider 2: NASA Image & Video Library (Public Domain, Keyless) ──────────

fn fetch_nasa_page(
    query: &ExternalSourceQuery,
    installed_ids: &BTreeSet<String>,
) -> Result<ExternalSourcePageResult, String> {
    let page = query.page.max(1);
    let q = if query.search.trim().is_empty() {
        "timelapse"
    } else {
        query.search.trim()
    };
    let path = format!(
        "/search?q={}&media_type=video&page={page}&page_size=24",
        url_encode_component(q)
    );
    let body = http_get_bytes("images-api.nasa.gov", &path, MAX_JSON_BYTES)?;
    let root: Value = serde_json::from_slice(&body)
        .map_err(|e| format!("Invalid NASA API JSON response: {e}"))?;
    parse_nasa_response(&root, page, installed_ids)
}

fn parse_nasa_response(
    root: &Value,
    page: u32,
    installed_ids: &BTreeSet<String>,
) -> Result<ExternalSourcePageResult, String> {
    let collection = root
        .get("collection")
        .ok_or_else(|| "NASA API response missing `collection`".to_string())?;
    let total_count = collection
        .get("metadata")
        .and_then(|m| m.get("total_hits"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let total_pages = ((total_count.min(2400)).div_ceil(24) as u32).max(1);
    let entries = collection
        .get("items")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let mut items = Vec::with_capacity(entries.len());
    for entry in entries {
        let Some(meta) = entry
            .get("data")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
        else {
            continue;
        };
        let Some(nasa_id) = meta.get("nasa_id").and_then(Value::as_str) else {
            continue;
        };
        let title = meta
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(nasa_id)
            .trim()
            .to_string();
        let raw_desc = meta
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let description = truncate_chars(&strip_html_basic(raw_desc), 260);
        let center = meta.get("center").and_then(Value::as_str).unwrap_or("NASA");
        let preview_url = entry
            .get("links")
            .and_then(Value::as_array)
            .and_then(|links| {
                links
                    .iter()
                    .find(|l| l.get("rel").and_then(Value::as_str) == Some("preview"))
                    .or_else(|| links.first())
            })
            .and_then(|l| l.get("href"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .replace("http://", "https://")
            .replace(' ', "%20");
        let manifest_url = format!(
            "https://images-api.nasa.gov/asset/{}",
            url_encode_component(nasa_id)
        );
        let mut tags: Vec<String> = meta
            .get("keywords")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .take(4)
                    .collect()
            })
            .unwrap_or_default();
        if !tags.iter().any(|t| t.eq_ignore_ascii_case("Space")) {
            tags.insert(0, "Space".to_string());
        }
        let id = format!("nasa-{}", sanitize_folder_slug(nasa_id));

        items.push(ExternalWallpaperItem {
            installed: installed_ids.contains(&id),
            id,
            source: "nasa".to_string(),
            title,
            description,
            preview_url,
            download_url: manifest_url,
            source_url: format!("https://images.nasa.gov/details/{nasa_id}"),
            author: format!("NASA ({center})"),
            license: "Public Domain (NASA)".to_string(),
            wallpaper_type: "Video".to_string(),
            resolution: Some("HD MP4".to_string()),
            file_size_bytes: 0,
            tags,
        });
    }

    Ok(ExternalSourcePageResult {
        source: "nasa".to_string(),
        page,
        total_pages,
        total_count,
        items,
        error: None,
    })
}

fn resolve_nasa_mp4_url(manifest_url: &str) -> Result<String, String> {
    validate_allowed_download_url(manifest_url)?;
    let (host, path) = split_https_url(manifest_url)?;
    let body = http_get_bytes(&host, &path, MAX_JSON_BYTES)?;
    let root: Value = serde_json::from_slice(&body)
        .map_err(|e| format!("Failed to parse NASA asset manifest: {e}"))?;
    let hrefs: Vec<String> = root
        .get("collection")
        .and_then(|c| c.get("items"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|it| it.get("href").and_then(Value::as_str))
                .map(|s| s.replace("http://", "https://").replace(' ', "%20"))
                .filter(|s| s.to_ascii_lowercase().ends_with(".mp4"))
                .collect()
        })
        .unwrap_or_default();
    if hrefs.is_empty() {
        return Err("No MP4 video stream found in this NASA asset".to_string());
    }
    // Prefer balanced HD `~medium.mp4`, then `~large.mp4`, then `~orig.mp4`, then any `.mp4`.
    for preferred in ["~medium.mp4", "~large.mp4", "~orig.mp4", "~small.mp4"] {
        if let Some(hit) = hrefs
            .iter()
            .find(|u| u.to_ascii_lowercase().ends_with(preferred))
        {
            return Ok(hit.clone());
        }
    }
    Ok(hrefs[0].clone())
}

// ── Provider 3: Wikimedia Commons Looped Videos (CC0 / Public Domain / CC-BY) ─

const WIKIMEDIA_DEFAULT_CATEGORIES: &[&str] = &[
    "Category:Time-lapse_videos",
    "Category:Looped_videos",
    "Category:Videos_of_clouds",
    "Category:Videos_of_water",
    "Category:Videos_of_nature",
    "Category:Videos_of_night_skies",
];

fn fetch_wikimedia_page(
    query: &ExternalSourceQuery,
    installed_ids: &BTreeSet<String>,
) -> Result<ExternalSourcePageResult, String> {
    let page = query.page.max(1);
    let trimmed = query.search.trim();
    let (path, cat_total_pages) = if trimmed.is_empty() {
        let idx = ((page - 1) as usize).min(WIKIMEDIA_DEFAULT_CATEGORIES.len() - 1);
        let cat = WIKIMEDIA_DEFAULT_CATEGORIES[idx];
        (
            format!(
                "/w/api.php?action=query&generator=categorymembers&gcmtitle={}&gcmtype=file&gcmlimit=16&prop=imageinfo&iiprop=url|size|mime|extmetadata&iiextmetadatafilter=LicenseShortName|Artist|ImageDescription&iiurlwidth=360&format=json",
                url_encode_component(cat)
            ),
            Some(WIKIMEDIA_DEFAULT_CATEGORIES.len() as u32),
        )
    } else {
        let offset = (page - 1) * 16;
        let full_q = format!("filetype:video {trimmed}");
        (
            format!(
                "/w/api.php?action=query&generator=search&gsrnamespace=6&gsrsearch={}&gsrlimit=16&gsroffset={offset}&prop=imageinfo&iiprop=url|size|mime|extmetadata&iiextmetadatafilter=LicenseShortName|Artist|ImageDescription&iiurlwidth=360&format=json",
                url_encode_component(&full_q)
            ),
            None,
        )
    };

    let body = http_get_bytes("commons.wikimedia.org", &path, MAX_JSON_BYTES)?;
    let root: Value = serde_json::from_slice(&body)
        .map_err(|e| format!("Invalid Wikimedia Commons JSON response: {e}"))?;
    let mut parsed = parse_wikimedia_response(&root, page, installed_ids)?;
    if let Some(tp) = cat_total_pages {
        parsed.total_pages = tp;
    }
    Ok(parsed)
}

fn parse_wikimedia_response(
    root: &Value,
    page: u32,
    installed_ids: &BTreeSet<String>,
) -> Result<ExternalSourcePageResult, String> {
    if let Some(err_info) = root
        .get("error")
        .and_then(|e| e.get("info"))
        .and_then(Value::as_str)
    {
        return Err(format!("Wikimedia Commons: {err_info}"));
    }
    let pages_obj = root
        .get("query")
        .and_then(|q| q.get("pages"))
        .and_then(Value::as_object);
    let Some(pages) = pages_obj else {
        return Ok(ExternalSourcePageResult {
            source: "wikimedia".to_string(),
            page,
            total_pages: page,
            total_count: 0,
            items: Vec::new(),
            error: None,
        });
    };

    let mut items = Vec::new();
    for entry in pages.values() {
        let Some(raw_title) = entry.get("title").and_then(Value::as_str) else {
            continue;
        };
        let Some(ii) = entry
            .get("imageinfo")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
        else {
            continue;
        };
        let mime = ii.get("mime").and_then(Value::as_str).unwrap_or("");
        if !matches!(mime, "video/webm" | "video/mp4" | "video/ogg") {
            continue;
        }
        let Some(download_url) = ii.get("url").and_then(Value::as_str) else {
            continue;
        };
        let extmeta = ii.get("extmetadata");
        let license = extmeta
            .and_then(|m| m.get("LicenseShortName"))
            .and_then(|v| v.get("value"))
            .and_then(Value::as_str)
            .map(strip_html_basic)
            .unwrap_or_default();
        if !is_open_wikimedia_license(&license) {
            continue;
        }
        let author = extmeta
            .and_then(|m| m.get("Artist"))
            .and_then(|v| v.get("value"))
            .and_then(Value::as_str)
            .map(strip_html_basic)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Wikimedia Commons Contributor".to_string());
        let desc = extmeta
            .and_then(|m| m.get("ImageDescription"))
            .and_then(|v| v.get("value"))
            .and_then(Value::as_str)
            .map(|s| truncate_chars(&strip_html_basic(s), 240))
            .unwrap_or_default();
        let preview_url = ii
            .get("thumburl")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let width = ii.get("width").and_then(Value::as_u64).unwrap_or(0);
        let height = ii.get("height").and_then(Value::as_u64).unwrap_or(0);
        let file_size_bytes = ii.get("size").and_then(Value::as_u64).unwrap_or(0);
        if file_size_bytes > MAX_WALLPAPER_DOWNLOAD_BYTES as u64 {
            continue;
        }
        let resolution = if width > 0 && height > 0 {
            Some(format!("{width} x {height}"))
        } else {
            None
        };
        let clean_title = raw_title
            .strip_prefix("File:")
            .unwrap_or(raw_title)
            .rsplit_once('.')
            .map_or(raw_title, |(stem, _)| stem)
            .replace('_', " ");
        let source_url = ii
            .get("descriptionurl")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                format!(
                    "https://commons.wikimedia.org/wiki/{}",
                    url_encode_component(raw_title)
                )
            });
        let id = format!("wm-{:012x}", fnv1a_64(raw_title.as_bytes()));

        items.push(ExternalWallpaperItem {
            installed: installed_ids.contains(&id),
            id,
            source: "wikimedia".to_string(),
            title: clean_title,
            description: desc,
            preview_url,
            download_url: download_url.to_string(),
            source_url,
            author: truncate_chars(&author, 80),
            license,
            wallpaper_type: "Video".to_string(),
            resolution,
            file_size_bytes,
            tags: vec!["Wikimedia".to_string(), "Loop".to_string()],
        });
    }

    items.sort_by(|a, b| a.title.cmp(&b.title));
    let has_more = root.get("continue").is_some();
    let total_pages = if has_more { page + 1 } else { page };
    let total_count = items.len() as u64;

    Ok(ExternalSourcePageResult {
        source: "wikimedia".to_string(),
        page,
        total_pages,
        total_count,
        items,
        error: None,
    })
}

fn is_open_wikimedia_license(lic: &str) -> bool {
    let low = lic.to_ascii_lowercase();
    low.contains("cc0")
        || low.contains("public domain")
        || low.contains("pd-")
        || low.starts_with("pd")
        || low.contains("cc by")
        || low.contains("cc-by")
}

// ── Provider 4: Pexels Videos API (Free user API key, 4K MP4 loops) ──────────

fn fetch_pexels_page(
    query: &ExternalSourceQuery,
    installed_ids: &BTreeSet<String>,
    api_key: Option<&str>,
) -> Result<ExternalSourcePageResult, String> {
    let key = api_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            "Pexels 4K video search requires a free API key. Get one at pexels.com/api and paste it in Settings → Free Video Sources."
                .to_string()
        })?;
    let page = query.page.max(1);
    let search = query.search.trim();
    let path = if search.is_empty() {
        format!("/videos/popular?per_page=24&page={page}")
    } else {
        format!(
            "/videos/search?query={}&orientation=landscape&per_page=24&page={page}",
            url_encode_component(search)
        )
    };
    let auth_header = format!("Authorization: {key}\r\n");
    let raw =
        http_get_bytes_with_header("api.pexels.com", &path, MAX_JSON_BYTES, Some(&auth_header))?;
    let text = String::from_utf8_lossy(&raw);
    parse_pexels_json(&text, page, installed_ids)
}

fn parse_pexels_json(
    text: &str,
    page: u32,
    installed_ids: &BTreeSet<String>,
) -> Result<ExternalSourcePageResult, String> {
    let json: Value =
        serde_json::from_str(text).map_err(|e| format!("Invalid Pexels JSON: {e}"))?;
    let total_count = json
        .get("total_results")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let per_page = json
        .get("per_page")
        .and_then(Value::as_u64)
        .unwrap_or(24)
        .max(1);
    let total_pages = total_count.div_ceil(per_page).clamp(1, 50) as u32;

    let mut items = Vec::new();
    if let Some(arr) = json.get("videos").and_then(Value::as_array) {
        for v in arr {
            let Some(num_id) = v.get("id").and_then(Value::as_u64) else {
                continue;
            };
            let id = format!("px-{num_id}");
            let files = v.get("video_files").and_then(Value::as_array);
            // Pick highest-resolution landscape MP4 up to 3840px wide (4K).
            let best_file = files.and_then(|list| {
                list.iter()
                    .filter(|f| {
                        let ft = f.get("file_type").and_then(Value::as_str).unwrap_or("");
                        let w = f.get("width").and_then(Value::as_u64).unwrap_or(0);
                        let h = f.get("height").and_then(Value::as_u64).unwrap_or(0);
                        ft.contains("mp4") && w >= h && w > 0 && w <= 3840
                    })
                    .max_by_key(|f| f.get("width").and_then(Value::as_u64).unwrap_or(0))
            });
            let Some(bf) = best_file else { continue };
            let Some(download_url) = bf.get("link").and_then(Value::as_str) else {
                continue;
            };
            let w = bf.get("width").and_then(Value::as_u64).unwrap_or(0);
            let h = bf.get("height").and_then(Value::as_u64).unwrap_or(0);
            let dur = v.get("duration").and_then(Value::as_u64).unwrap_or(0);
            let author = v
                .get("user")
                .and_then(|u| u.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("Pexels Creator")
                .to_string();
            let preview_url = v
                .get("image")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let source_url = v
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("https://www.pexels.com/videos/")
                .to_string();
            let resolution = (w > 0 && h > 0).then(|| format!("{w} x {h}"));
            let quality_tag = if w >= 3840 {
                "4K"
            } else if w >= 2560 {
                "1440p"
            } else {
                "HD"
            };
            let title = format!("Pexels {quality_tag} Loop #{num_id}");
            items.push(ExternalWallpaperItem {
                id: id.clone(),
                source: "pexels".to_string(),
                title,
                description: format!("{dur}s MP4 video loop by {author} ({quality_tag})"),
                preview_url,
                download_url: download_url.to_string(),
                source_url,
                author,
                license: "Pexels License (Free)".to_string(),
                wallpaper_type: "Video".to_string(),
                resolution,
                file_size_bytes: 0,
                tags: vec![
                    "Video".to_string(),
                    quality_tag.to_string(),
                    "Pexels".to_string(),
                ],
                installed: installed_ids.contains(&id),
            });
        }
    }

    Ok(ExternalSourcePageResult {
        source: "pexels".to_string(),
        page,
        total_pages,
        total_count,
        items,
        error: None,
    })
}

// ── Provider 5: Pixabay Videos API (Free user API key, 4K/HD MP4 loops) ───────

fn fetch_pixabay_page(
    query: &ExternalSourceQuery,
    installed_ids: &BTreeSet<String>,
    api_key: Option<&str>,
) -> Result<ExternalSourcePageResult, String> {
    let key = api_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            "Pixabay 4K video search requires a free API key. Get one at pixabay.com/api/docs and paste it in Settings → Free Video Sources."
                .to_string()
        })?;
    let page = query.page.max(1);
    let q = if query.search.trim().is_empty() {
        "abstract loop"
    } else {
        query.search.trim()
    };
    let path = format!(
        "/api/videos/?key={}&q={}&video_type=all&safesearch=true&per_page=24&page={page}",
        url_encode_component(key),
        url_encode_component(q)
    );
    let raw = http_get_bytes("pixabay.com", &path, MAX_JSON_BYTES)?;
    let text = String::from_utf8_lossy(&raw);
    parse_pixabay_json(&text, page, installed_ids)
}

fn parse_pixabay_json(
    text: &str,
    page: u32,
    installed_ids: &BTreeSet<String>,
) -> Result<ExternalSourcePageResult, String> {
    let json: Value =
        serde_json::from_str(text).map_err(|e| format!("Invalid Pixabay JSON: {e}"))?;
    let total_count = json.get("totalHits").and_then(Value::as_u64).unwrap_or(0);
    let total_pages = total_count.div_ceil(24).clamp(1, 25) as u32;

    let mut items = Vec::new();
    if let Some(arr) = json.get("hits").and_then(Value::as_array) {
        for v in arr {
            let Some(num_id) = v.get("id").and_then(Value::as_u64) else {
                continue;
            };
            let id = format!("pb-{num_id}");
            let videos = v.get("videos");
            let best = videos
                .and_then(|vs| vs.get("large").or_else(|| vs.get("medium")))
                .filter(|obj| {
                    obj.get("url")
                        .and_then(Value::as_str)
                        .is_some_and(|u| !u.is_empty())
                });
            let Some(bf) = best else { continue };
            let Some(download_url) = bf.get("url").and_then(Value::as_str) else {
                continue;
            };
            let w = bf.get("width").and_then(Value::as_u64).unwrap_or(0);
            let h = bf.get("height").and_then(Value::as_u64).unwrap_or(0);
            let size = bf.get("size").and_then(Value::as_u64).unwrap_or(0);
            let preview_url = bf
                .get("thumbnail")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let author = v
                .get("user")
                .and_then(Value::as_str)
                .unwrap_or("Pixabay Creator")
                .to_string();
            let raw_tags = v.get("tags").and_then(Value::as_str).unwrap_or("");
            let mut tags: Vec<String> = raw_tags
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .take(4)
                .map(capitalize)
                .collect();
            let title = if let Some(first) = tags.first() {
                format!("{first} #{num_id}")
            } else {
                format!("Pixabay Loop #{num_id}")
            };
            if !tags.iter().any(|t| t.eq_ignore_ascii_case("video")) {
                tags.insert(0, "Video".to_string());
            }
            let source_url = v
                .get("pageURL")
                .and_then(Value::as_str)
                .unwrap_or("https://pixabay.com/videos/")
                .to_string();
            let resolution = (w > 0 && h > 0).then(|| format!("{w} x {h}"));
            items.push(ExternalWallpaperItem {
                id: id.clone(),
                source: "pixabay".to_string(),
                title,
                description: format!("Free Pixabay video loop by {author}"),
                preview_url,
                download_url: download_url.to_string(),
                source_url,
                author,
                license: "Pixabay Content License".to_string(),
                wallpaper_type: "Video".to_string(),
                resolution,
                file_size_bytes: size,
                tags,
                installed: installed_ids.contains(&id),
            });
        }
    }

    Ok(ExternalSourcePageResult {
        source: "pixabay".to_string(),
        page,
        total_pages,
        total_count,
        items,
        error: None,
    })
}

// ── Direct HTTPS 4K Media URL Importer & Local Workshop Video Extractor ──────

/// Returns `true` when `raw_url` points to a YouTube domain (`youtube.com`, `youtu.be`, `youtube-nocookie.com`).
#[must_use]
pub fn is_youtube_url(raw_url: &str) -> bool {
    let Ok((host, _)) = split_https_url(raw_url.trim()) else {
        return false;
    };
    let h = host.to_ascii_lowercase();
    matches!(
        h.as_str(),
        "youtube.com"
            | "www.youtube.com"
            | "m.youtube.com"
            | "music.youtube.com"
            | "youtu.be"
            | "www.youtu.be"
            | "youtube-nocookie.com"
            | "www.youtube-nocookie.com"
    )
}

/// Extracts and validates an 11-character YouTube video ID from standard YouTube URLs.
#[must_use]
pub fn parse_youtube_video_id(raw_url: &str) -> Option<String> {
    let trimmed = raw_url.trim();
    let (host, path) = split_https_url(trimmed).ok()?;
    let h = host.to_ascii_lowercase();
    let (path_only, query) = match path.find('?') {
        Some(idx) => (&path[..idx], &path[idx + 1..]),
        None => (path.as_str(), ""),
    };
    let query_no_frag = query.split('#').next().unwrap_or(query);
    let path_no_frag = path_only.split('#').next().unwrap_or(path_only);

    let candidate: Option<&str> = if h == "youtu.be" || h == "www.youtu.be" {
        path_no_frag.trim_matches('/').split('/').next()
    } else if matches!(
        h.as_str(),
        "youtube.com"
            | "www.youtube.com"
            | "m.youtube.com"
            | "music.youtube.com"
            | "youtube-nocookie.com"
            | "www.youtube-nocookie.com"
    ) {
        if let Some(id) = query_no_frag.split('&').find_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            (k == "v").then_some(v)
        }) {
            Some(id)
        } else {
            let mut segs = path_no_frag.trim_matches('/').split('/');
            match segs.next() {
                Some("embed" | "shorts" | "live" | "v") => segs.next(),
                _ => None,
            }
        }
    } else {
        None
    };

    let id = candidate?.trim();
    if id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        Some(id.to_string())
    } else {
        None
    }
}

/// Generates a lightweight, low-RAM Web wallpaper backed by YouTube's official
/// `youtube-nocookie.com/embed/<id>` IFrame Player API (no video downloading or extraction).
/// Requests the highest available playback quality (`highres`, up to 4K) and integrates
/// with Rustify's pause/resume and mute/unmute controls.
pub fn create_youtube_embed_wallpaper(
    raw_url: &str,
    title_override: Option<&str>,
) -> Result<(PathBuf, String), String> {
    create_youtube_embed_wallpaper_into(raw_url, title_override, &external_downloads_dir(), true)
}

/// Testable core for [`create_youtube_embed_wallpaper`].
pub fn create_youtube_embed_wallpaper_into(
    raw_url: &str,
    title_override: Option<&str>,
    downloads_root: &Path,
    fetch_thumbnail: bool,
) -> Result<(PathBuf, String), String> {
    let video_id = parse_youtube_video_id(raw_url).ok_or_else(|| {
        "Invalid YouTube URL. Paste an https://youtube.com/watch?v=... or https://youtu.be/... link."
            .to_string()
    })?;
    let id = format!("yt-{video_id}");
    let dir = downloads_root.join(&id);
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create `{}`: {e}", dir.display()))?;

    let title = title_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("YouTube Wallpaper ({video_id})"));

    let html = format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="color-scheme" content="dark" />
<meta name="referrer" content="strict-origin-when-cross-origin" />
<title>YouTube Wallpaper</title>
<style>
  html, body {{
    margin: 0;
    padding: 0;
    width: 100%;
    height: 100%;
    overflow: hidden;
    background: #000;
  }}
  #player-frame {{
    position: fixed;
    inset: 0;
    width: 100vw;
    height: 100vh;
    border: 0;
    pointer-events: none;
  }}
  #player-shield {{
    position: fixed;
    inset: 0;
    z-index: 2;
    background: transparent;
    pointer-events: none;
  }}
  #offline-fallback {{
    position: fixed;
    inset: 0;
    z-index: 3;
    display: none;
    align-items: flex-end;
    justify-content: flex-start;
    padding: 20px;
    background: #000 center/cover no-repeat url("preview.jpg");
  }}
  #offline-fallback.is-visible {{
    display: flex;
  }}
  #offline-badge {{
    font: 500 12px/1.4 "Segoe UI", system-ui, sans-serif;
    color: rgba(255,255,255,0.88);
    background: rgba(12,14,18,0.72);
    border: 1px solid rgba(255,255,255,0.14);
    border-radius: 6px;
    padding: 6px 10px;
    backdrop-filter: blur(8px);
  }}
</style>
</head>
<body>
<div id="player-frame" tabindex="-1"></div>
<div id="player-shield" aria-hidden="true"></div>
<div id="offline-fallback"><span id="offline-badge">Offline — reconnect to stream YouTube video</span></div>
<script>
  const VIDEO_ID = "{video_id}";
  let player = null;
  let playerReady = false;
  let desiredMuted = true;
  let desiredVolume = 100;
  let isPaused = false;
  let loopTimer = null;
  const offlineEl = document.getElementById("offline-fallback");

  function setOfflineVisible(visible) {{
    if (offlineEl) offlineEl.classList.toggle("is-visible", Boolean(visible));
  }}
  function clearLoopTimer() {{
    if (loopTimer !== null) {{
      clearInterval(loopTimer);
      loopTimer = null;
    }}
  }}
  function startLoopTimer() {{
    if (loopTimer !== null || isPaused) return;
    // Seek back just before EOF to avoid YouTube's stop/buffer/reload flash and end-screen chrome.
    loopTimer = setInterval(function() {{
      if (!player || !playerReady || isPaused) return;
      try {{
        const dur = player.getDuration();
        const cur = player.getCurrentTime();
        if (dur > 1.5 && cur >= dur - 0.35) {{
          player.seekTo(0, true);
        }}
      }} catch (_) {{}}
    }}, 120);
  }}

  setOfflineVisible(!navigator.onLine);
  window.addEventListener("offline", function() {{
    clearLoopTimer();
    setOfflineVisible(true);
  }});
  window.addEventListener("online", function() {{
    setOfflineVisible(false);
    if (!player) location.reload();
    else if (!isPaused && playerReady) {{
      try {{ player.playVideo(); startLoopTimer(); }} catch (_) {{}}
    }}
  }});

  function applyAudioState() {{
    if (!player || !playerReady) return;
    try {{
      player.setVolume(desiredVolume);
      if (desiredMuted || desiredVolume <= 0) player.mute();
      else player.unMute();
    }} catch (_) {{}}
  }}

  function pickTargetQuality() {{
    const dpr = Math.max(1, Number(window.devicePixelRatio) || 1);
    const w = Math.max(window.innerWidth, window.screen.width || 0) * dpr;
    const h = Math.max(window.innerHeight, window.screen.height || 0) * dpr;
    if (w >= 2560 || h >= 1440) return "hd2160";
    if (w >= 1920 || h >= 1080) return "hd1440";
    if (w >= 1280 || h >= 720) return "hd1080";
    return "hd720";
  }}

  function requestHighestQuality() {{
    if (!player || !playerReady) return;
    const target = pickTargetQuality();
    try {{
      if (typeof player.setPlaybackQualityRange === "function") {{
        player.setPlaybackQualityRange(target, "highres");
      }}
      if (typeof player.setPlaybackQuality === "function") {{
        player.setPlaybackQuality(target);
      }}
    }} catch (_) {{}}
  }}
  window.addEventListener("resize", function() {{
    if (player && playerReady) {{
      try {{ player.setSize(window.innerWidth, window.innerHeight); }} catch (_) {{}}
      requestHighestQuality();
    }}
  }});

  window.wallpaperPropertyListener = {{
    applyGeneralProperties: function(props) {{
      if (props && typeof props.__rustifyMuted === "boolean") {{
        desiredMuted = props.__rustifyMuted;
        applyAudioState();
      }}
    }},
    applyUserProperties: function(props) {{
      if (props && props.yt_volume && typeof props.yt_volume.value === "number") {{
        desiredVolume = Math.max(0, Math.min(100, props.yt_volume.value));
        applyAudioState();
      }}
    }},
    setPaused: function(paused) {{
      isPaused = Boolean(paused);
      if (isPaused) clearLoopTimer();
      if (!player || !playerReady) return;
      try {{
        if (isPaused) player.pauseVideo();
        else {{
          player.playVideo();
          startLoopTimer();
        }}
      }} catch (_) {{}}
    }},
    __rustifyOnMuted: function(muted) {{
      desiredMuted = Boolean(muted);
      applyAudioState();
    }}
  }};

  window.onYouTubeIframeAPIReady = function() {{
    const targetQuality = pickTargetQuality();
    player = new YT.Player("player-frame", {{
      host: "https://www.youtube-nocookie.com",
      width: String(window.innerWidth || 1920),
      height: String(window.innerHeight || 1080),
      videoId: VIDEO_ID,
      playerVars: {{
        autoplay: 1,
        controls: 0,
        disablekb: 1,
        enablejsapi: 1,
        fs: 0,
        iv_load_policy: 3,
        modestbranding: 1,
        origin: window.location.origin,
        playsinline: 1,
        rel: 0,
        vq: targetQuality
      }},
      events: {{
        onReady: function() {{
          playerReady = true;
          const iframe = document.getElementById("player-frame");
          if (iframe) {{
            iframe.setAttribute("tabindex", "-1");
            iframe.style.pointerEvents = "none";
          }}
          setOfflineVisible(false);
          applyAudioState();
          requestHighestQuality();
          if (isPaused) {{
            player.pauseVideo();
          }} else {{
            player.playVideo();
            startLoopTimer();
          }}
        }},
        onPlaybackQualityChange: function() {{
          if (!isPaused) requestHighestQuality();
        }},
        onStateChange: function(ev) {{
          if (!ev) return;
          if (ev.data === YT.PlayerState.PLAYING) {{
            requestHighestQuality();
            startLoopTimer();
          }} else if (ev.data === YT.PlayerState.PAUSED && !isPaused) {{
            try {{ player.playVideo(); }} catch (_) {{}}
          }} else if (ev.data === YT.PlayerState.ENDED && !isPaused) {{
            try {{
              player.seekTo(0, true);
              player.playVideo();
              startLoopTimer();
            }} catch (_) {{}}
          }}
        }}
      }}
    }});
  }};
</script>
<script src="https://www.youtube.com/iframe_api" async></script>
</body>
</html>
"#
    );

    fs::write(dir.join("index.html"), html)
        .map_err(|e| format!("Failed to write index.html: {e}"))?;

    let mut preview_name: Option<String> = None;
    if fetch_thumbnail {
        let thumb_url = format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg");
        let thumb_path = dir.join("preview.jpg");
        if !thumb_path.is_file() {
            let tmp = dir.join("preview.jpg.tmp");
            if download_url_to_file(&thumb_url, &tmp, 4 * 1024 * 1024).is_ok() {
                let _ = fs::rename(&tmp, &thumb_path);
            } else {
                let _ = fs::remove_file(&tmp);
            }
        }
        if thumb_path.is_file() {
            preview_name = Some("preview.jpg".to_string());
        }
    }

    let project_json = serde_json::json!({
        "title": title,
        "type": "web",
        "file": "index.html",
        "preview": preview_name,
        "description": "Official YouTube embedded stream (highest quality, low-RAM WebView2 host)",
        "contentrating": "Everyone",
        "tags": ["Web", "YouTube Embed", "Stream"],
        "workshopid": id,
        "general": {
            "properties": {
                "yt_volume": {
                    "text": "Stream Volume",
                    "type": "slider",
                    "value": 100,
                    "min": 0,
                    "max": 100,
                    "step": 1,
                    "order": 1
                }
            }
        }
    });
    let pretty = serde_json::to_string_pretty(&project_json)
        .map_err(|e| format!("Failed to encode project.json: {e}"))?;
    fs::write(dir.join("project.json"), pretty)
        .map_err(|e| format!("Failed to write project.json: {e}"))?;

    Ok((dir, title))
}

/// Validates a user-provided direct media URL (`.mp4`, `.webm`, `.mkv`, `.mov`, `.avi`,
/// `.gif`, `.png`, `.jpg`, `.jpeg`, `.webp`), requiring HTTPS and blocking loopback/private hosts.
pub fn validate_direct_media_url(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    let (host, path) = split_https_url(trimmed)?;
    let bare_host = host
        .split(':')
        .next()
        .unwrap_or(&host)
        .trim_matches(['[', ']'])
        .to_ascii_lowercase();
    if bare_host == "localhost" || bare_host.ends_with(".local") || bare_host.ends_with(".internal")
    {
        return Err(format!("Blocked local/internal host `{bare_host}`"));
    }
    if let Ok(ip) = bare_host.parse::<std::net::IpAddr>() {
        let forbidden = match ip {
            std::net::IpAddr::V4(v4) => {
                v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified()
            }
            std::net::IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified(),
        };
        if forbidden {
            return Err(format!("Blocked private/loopback IP `{bare_host}`"));
        }
    }
    let clean_path = path.split('?').next().unwrap_or(&path).to_ascii_lowercase();
    let allowed_ext = [
        ".mp4", ".webm", ".mkv", ".mov", ".avi", ".ogv", ".gif", ".png", ".jpg", ".jpeg", ".webp",
    ]
    .iter()
    .any(|ext| clean_path.ends_with(ext));
    if !allowed_ext {
        return Err(
            "URL must point directly to a video or image file (.mp4, .webm, .mkv, .mov, .gif, .png, .jpg, .webp)."
                .to_string(),
        );
    }
    Ok(trimmed.to_string())
}

/// Downloads a direct HTTPS 4K video/image/GIF URL into `%LOCALAPPDATA%\Rustify\downloads\url-<hash>\`,
/// writes a standalone `project.json`, and returns `(dir, title)`.
pub fn download_direct_media_url<F>(
    raw_url: &str,
    title_override: Option<&str>,
    mut on_progress: F,
) -> Result<(PathBuf, String), String>
where
    F: FnMut(ExternalDownloadProgress),
{
    let url = validate_direct_media_url(raw_url)?;
    let (host, path) = split_https_url(&url)?;
    let ext = infer_media_extension(&url, "Video");
    let is_video = matches!(ext, "mp4" | "webm" | "ogv" | "mkv" | "mov" | "avi");
    let hash = fnv1a64(url.as_bytes());
    let id = format!("url-{hash:012x}");
    let dir = external_downloads_dir().join(&id);
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create `{}`: {e}", dir.display()))?;

    let filename = format!("wallpaper.{ext}");
    let media_path = dir.join(&filename);
    let tmp_path = dir.join(format!("{filename}.tmp"));

    on_progress(ExternalDownloadProgress {
        id: id.clone(),
        stage: "connecting".to_string(),
        percent: 0,
        downloaded_bytes: 0,
        total_bytes: 0,
        message: "Connecting to direct media URL…".to_string(),
    });

    if !media_path.is_file() {
        let mut file = fs::File::create(&tmp_path)
            .map_err(|e| format!("Failed to create `{}`: {e}", tmp_path.display()))?;
        let mut downloaded: u64 = 0;
        let mut last_emit = Instant::now();
        let mut last_pct: u8 = 255;
        let stream_res = http_get_stream_with_header(
            &host,
            &path,
            MAX_WALLPAPER_DOWNLOAD_BYTES,
            None,
            |chunk, total| {
                file.write_all(chunk)
                    .map_err(|e| format!("Failed writing chunk: {e}"))?;
                downloaded = downloaded.saturating_add(chunk.len() as u64);
                let pct = downloaded
                    .saturating_mul(100)
                    .checked_div(total)
                    .map_or(0, |p| p.min(99) as u8);
                if last_pct == 255
                    || pct >= last_pct.saturating_add(2)
                    || last_emit.elapsed().as_millis() >= 60
                {
                    last_pct = pct;
                    last_emit = Instant::now();
                    on_progress(ExternalDownloadProgress {
                        id: id.clone(),
                        stage: "downloading".to_string(),
                        percent: pct,
                        downloaded_bytes: downloaded,
                        total_bytes: total,
                        message: "Downloading direct media…".to_string(),
                    });
                }
                Ok(())
            },
        );
        if let Err(err) = stream_res {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
        file.flush()
            .map_err(|e| format!("Failed flushing download: {e}"))?;
        if media_path.exists() {
            let _ = fs::remove_file(&media_path);
        }
        fs::rename(&tmp_path, &media_path).map_err(|e| format!("Failed saving file: {e}"))?;
    }

    let derived_title = path
        .split('?')
        .next()
        .unwrap_or(&path)
        .rsplit('/')
        .next()
        .unwrap_or("Imported Wallpaper")
        .rsplit_once('.')
        .map(|(stem, _)| stem)
        .unwrap_or("Imported Wallpaper")
        .replace(['-', '_', '+'], " ")
        .replace("%20", " ")
        .trim()
        .to_string();
    let title = title_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            if derived_title.is_empty() {
                "Direct URL Wallpaper".to_string()
            } else {
                derived_title
            }
        });
    let preview = (!is_video).then_some(filename.clone());
    let project_json = serde_json::json!({
        "title": title,
        "type": "video",
        "file": filename,
        "preview": preview,
        "description": format!("Imported from direct HTTPS URL ({host})"),
        "contentrating": "Everyone",
        "tags": [if is_video { "Video" } else { "Image" }, "URL Import"],
        "workshopid": id,
    });
    let pretty = serde_json::to_string_pretty(&project_json)
        .map_err(|e| format!("Failed to serialize project.json: {e}"))?;
    fs::write(dir.join("project.json"), pretty)
        .map_err(|e| format!("Failed to write project.json: {e}"))?;

    on_progress(ExternalDownloadProgress {
        id,
        stage: "saving".to_string(),
        percent: 100,
        downloaded_bytes: 0,
        total_bytes: 0,
        message: "Ready".to_string(),
    });
    Ok((dir, title))
}

/// Copies an already-downloaded local Steam Workshop video wallpaper into
/// `%LOCALAPPDATA%\Rustify\downloads\extracted-<id>\` as a standalone Rustify wallpaper
/// that no longer depends on Steam's Workshop directory or Wallpaper Engine.
pub fn extract_local_workshop_video(source_dir: &Path) -> Result<(PathBuf, String), String> {
    extract_local_workshop_video_into(source_dir, &external_downloads_dir())
}

/// Testable core for [`extract_local_workshop_video`].
pub fn extract_local_workshop_video_into(
    source_dir: &Path,
    downloads_root: &Path,
) -> Result<(PathBuf, String), String> {
    let project = rustify_scene::WallpaperProject::load_from_dir(source_dir)
        .map_err(|e| format!("Cannot read project.json: {e}"))?;
    if !matches!(
        project.wallpaper_type(),
        rustify_scene::WallpaperType::Video
    ) {
        return Err(
            "Only local Video wallpapers can be extracted as standalone videos.".to_string(),
        );
    }
    let src_media = project
        .resolve_entry_path(source_dir)
        .map_err(|e| format!("Cannot locate video file: {e}"))?;
    if !src_media.is_file() {
        return Err(format!(
            "Video file not found on disk: `{}`",
            src_media.display()
        ));
    }

    let raw_id = project
        .workshopid
        .as_ref()
        .and_then(|v| {
            v.as_str()
                .map(ToString::to_string)
                .or_else(|| v.as_u64().map(|n| n.to_string()))
        })
        .or_else(|| {
            source_dir
                .file_name()
                .and_then(|n| n.to_str())
                .map(ToString::to_string)
        })
        .unwrap_or_else(|| "video".to_string());
    let slug = sanitize_folder_slug(&raw_id);
    let dest_dir = downloads_root.join(format!("extracted-{slug}"));
    fs::create_dir_all(&dest_dir)
        .map_err(|e| format!("Failed to create `{}`: {e}", dest_dir.display()))?;

    let media_name = src_media
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("wallpaper.mp4")
        .to_string();
    let dest_media = dest_dir.join(&media_name);
    fs::copy(&src_media, &dest_media).map_err(|e| format!("Failed to copy video file: {e}"))?;

    let mut preview_name: Option<String> = None;
    for candidate in project.preview.as_deref().into_iter().chain([
        "preview.jpg",
        "preview.png",
        "preview.gif",
        "preview.jpeg",
    ]) {
        let trimmed = candidate.trim();
        if !trimmed.is_empty() && !trimmed.contains("..") {
            let p = source_dir.join(trimmed);
            if p.is_file() {
                let out_name = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("preview.jpg")
                    .to_string();
                if fs::copy(&p, dest_dir.join(&out_name)).is_ok() {
                    preview_name = Some(out_name);
                    break;
                }
            }
        }
    }

    let title = if project.title.trim().is_empty() {
        slug.clone()
    } else {
        project.title.trim().to_string()
    };
    let standalone = serde_json::json!({
        "title": title,
        "type": "video",
        "file": media_name,
        "preview": preview_name,
        "description": "Extracted standalone copy from local Workshop folder",
        "contentrating": project.contentrating.unwrap_or_else(|| "Everyone".to_string()),
        "tags": project.tags,
        "workshopid": format!("extracted-{slug}"),
    });
    let pretty = serde_json::to_string_pretty(&standalone)
        .map_err(|e| format!("Failed to encode project.json: {e}"))?;
    fs::write(dest_dir.join("project.json"), pretty)
        .map_err(|e| format!("Failed to write project.json: {e}"))?;

    Ok((dest_dir, title))
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

// ── Native Windows WinHttp Transport (RAII, Zero Extra Crates) ───────────────

struct WinHttpHandle(*mut c_void);

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Releases a valid WinHTTP handle owned by this RAII guard.
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn http_get_bytes(host: &str, path: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    http_get_bytes_with_header(host, path, max_bytes, None)
}

fn http_get_bytes_with_header(
    host: &str,
    path: &str,
    max_bytes: usize,
    extra_header: Option<&str>,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(64 * 1024);
    http_get_stream_with_header(host, path, max_bytes, extra_header, |chunk, _| {
        out.extend_from_slice(chunk);
        Ok(())
    })?;
    Ok(out)
}

fn download_url_to_file(url: &str, dest: &Path, max_bytes: usize) -> Result<(), String> {
    download_url_to_file_with_progress(url, dest, max_bytes, |_, _| {})
}

fn download_url_to_file_with_progress<P>(
    url: &str,
    dest: &Path,
    max_bytes: usize,
    mut on_progress: P,
) -> Result<(), String>
where
    P: FnMut(u64, u64),
{
    validate_allowed_download_url(url)?;
    let (host, path) = split_https_url(url)?;
    let mut file = fs::File::create(dest)
        .map_err(|e| format!("Failed to create `{}`: {e}", dest.display()))?;
    let mut downloaded: u64 = 0;
    http_get_stream(&host, &path, max_bytes, |chunk, total_bytes| {
        file.write_all(chunk)
            .map_err(|e| format!("Failed writing download chunk: {e}"))?;
        downloaded = downloaded.saturating_add(chunk.len() as u64);
        on_progress(downloaded, total_bytes);
        Ok(())
    })?;
    file.flush()
        .map_err(|e| format!("Failed flushing downloaded file: {e}"))
}

fn http_get_stream<F>(host: &str, path: &str, max_bytes: usize, on_chunk: F) -> Result<(), String>
where
    F: FnMut(&[u8], u64) -> Result<(), String>,
{
    http_get_stream_with_header(host, path, max_bytes, None, on_chunk)
}

fn http_get_stream_with_header<F>(
    host: &str,
    path: &str,
    max_bytes: usize,
    extra_header: Option<&str>,
    mut on_chunk: F,
) -> Result<(), String>
where
    F: FnMut(&[u8], u64) -> Result<(), String>,
{
    // Try automatic proxy first; if Windows AutoProxy / VPN triggers a transport error before
    // any bytes are delivered, fall back cleanly to direct (`NO_PROXY`).
    let mut delivered_any = false;
    let first = http_get_stream_once(
        host,
        path,
        max_bytes,
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        extra_header,
        |chunk, total| {
            delivered_any = true;
            on_chunk(chunk, total)
        },
    );
    match first {
        Ok(()) => Ok(()),
        Err(first_err) if !delivered_any => http_get_stream_once(
            host,
            path,
            max_bytes,
            WINHTTP_ACCESS_TYPE_NO_PROXY,
            extra_header,
            on_chunk,
        )
        .map_err(|_| first_err),
        Err(err) => Err(err),
    }
}

fn http_get_stream_once<F>(
    host: &str,
    path: &str,
    max_bytes: usize,
    access_type: WINHTTP_ACCESS_TYPE,
    extra_header: Option<&str>,
    mut on_chunk: F,
) -> Result<(), String>
where
    F: FnMut(&[u8], u64) -> Result<(), String>,
{
    let ua_w = encode_wide(USER_AGENT);
    let host_w = encode_wide(host);
    let safe_path = path.replace(' ', "%20");
    let path_w = encode_wide(&safe_path);
    let verb_w = encode_wide("GET");

    // SAFETY: All wide buffers outlive the WinHTTP calls; handles are closed on `Drop`.
    unsafe {
        let h_session = WinHttpOpen(
            PCWSTR::from_raw(ua_w.as_ptr()),
            access_type,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if h_session.is_null() {
            return Err("WinHttpOpen failed".to_string());
        }
        let session = WinHttpHandle(h_session);
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 30_000);

        let h_connect = WinHttpConnect(session.0, PCWSTR::from_raw(host_w.as_ptr()), 443, 0);
        if h_connect.is_null() {
            return Err(format!("WinHttpConnect({host}) failed"));
        }
        let connect = WinHttpHandle(h_connect);

        let h_req = WinHttpOpenRequest(
            connect.0,
            PCWSTR::from_raw(verb_w.as_ptr()),
            PCWSTR::from_raw(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if h_req.is_null() {
            return Err(format!("WinHttpOpenRequest({host}) failed"));
        }
        let req = WinHttpHandle(h_req);

        let redirect_policy = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS.to_le_bytes();
        let _ = WinHttpSetOption(
            Some(req.0),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&redirect_policy),
        );
        let accept_hdr = encode_wide("Accept: application/json, */*\r\n");
        let _ = WinHttpAddRequestHeaders(req.0, &accept_hdr[..accept_hdr.len() - 1], 0);
        if let Some(hdr) = extra_header {
            let hdr_w = encode_wide(hdr);
            let _ = WinHttpAddRequestHeaders(req.0, &hdr_w[..hdr_w.len() - 1], 0);
        }

        WinHttpSendRequest(req.0, None, None, 0, 0, 0)
            .map_err(|e| format!("HTTP request to {host} failed: {e}"))?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut())
            .map_err(|e| format!("HTTP response from {host} failed: {e}"))?;

        let mut status: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(std::ptr::from_mut(&mut status).cast()),
            &mut status_len,
            std::ptr::null_mut(),
        )
        .is_ok()
            && !(200..300).contains(&status)
        {
            if status == 429 {
                return Err(format!(
                    "{host} rate limit reached (HTTP 429). Please wait a few seconds and retry."
                ));
            }
            return Err(format!("{host} returned HTTP {status}"));
        }

        let mut content_len: u32 = 0;
        let mut content_len_size = std::mem::size_of::<u32>() as u32;
        let total_expected_bytes: u64 = if WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(std::ptr::from_mut(&mut content_len).cast()),
            &mut content_len_size,
            std::ptr::null_mut(),
        )
        .is_ok()
        {
            u64::from(content_len)
        } else {
            0
        };

        let mut total_read = 0usize;
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let mut avail: u32 = 0;
            WinHttpQueryDataAvailable(req.0, &mut avail)
                .map_err(|e| format!("WinHttpQueryDataAvailable failed: {e}"))?;
            if avail == 0 {
                break;
            }
            let want = (avail as usize).min(buf.len());
            let mut got: u32 = 0;
            WinHttpReadData(req.0, buf.as_mut_ptr().cast(), want as u32, &mut got)
                .map_err(|e| format!("WinHttpReadData failed: {e}"))?;
            if got == 0 {
                break;
            }
            total_read += got as usize;
            if total_read > max_bytes {
                return Err(format!(
                    "Download exceeded safety limit ({} MB)",
                    max_bytes / (1024 * 1024)
                ));
            }
            on_chunk(&buf[..got as usize], total_expected_bytes)?;
        }
        Ok(())
    }
}

/// Validates that a remote media/preview URL uses HTTPS on an allow-listed free provider host.
pub fn validate_allowed_download_url(url: &str) -> Result<(), String> {
    let (host, _) = split_https_url(url)?;
    let low = host.to_ascii_lowercase();
    let allowed = matches!(
        low.as_str(),
        "wallhaven.cc"
            | "w.wallhaven.cc"
            | "th.wallhaven.cc"
            | "images-api.nasa.gov"
            | "images-assets.nasa.gov"
            | "commons.wikimedia.org"
            | "upload.wikimedia.org"
            | "thumb.wikimedia.org"
            | "api.pexels.com"
            | "videos.pexels.com"
            | "images.pexels.com"
            | "pixabay.com"
            | "cdn.pixabay.com"
            | "i.vimeocdn.com"
            | "i.ytimg.com"
    );
    if !allowed {
        return Err(format!("Untrusted download host `{host}` blocked"));
    }
    Ok(())
}

fn split_https_url(url: &str) -> Result<(String, String), String> {
    let rest = url
        .trim()
        .strip_prefix("https://")
        .ok_or_else(|| format!("Only HTTPS URLs are permitted (got `{url}`)"))?;
    let (host, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if host.is_empty() || host.contains('@') || host.contains(' ') {
        return Err(format!("Malformed HTTPS host in `{url}`"));
    }
    Ok((host.to_string(), path.replace(' ', "%20")))
}

fn encode_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn url_encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn sanitize_folder_slug(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(64)
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

fn infer_media_extension(url: &str, wp_type: &str) -> &'static str {
    let base = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    for ext in [
        "mp4", "webm", "mkv", "mov", "avi", "ogv", "jpg", "jpeg", "png", "webp", "gif",
    ] {
        if base.ends_with(&format!(".{ext}")) {
            return if ext == "jpeg" { "jpg" } else { ext };
        }
    }
    if wp_type.eq_ignore_ascii_case("Video") {
        "mp4"
    } else {
        "jpg"
    }
}

fn infer_image_extension(url: &str) -> &'static str {
    let base = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    if base.ends_with(".png") {
        "png"
    } else if base.ends_with(".webp") {
        "webp"
    } else if base.ends_with(".gif") {
        "gif"
    } else {
        "jpg"
    }
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

fn strip_html_basic(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_allowed_https_hosts_and_blocks_untrusted_domains() {
        assert!(
            validate_allowed_download_url("https://w.wallhaven.cc/full/9d/wallhaven-9dp318.jpg")
                .is_ok()
        );
        assert!(
            validate_allowed_download_url(
                "https://images-assets.nasa.gov/video/demo/demo~medium.mp4"
            )
            .is_ok()
        );
        assert!(
            validate_allowed_download_url(
                "https://upload.wikimedia.org/wikipedia/commons/a/ab/Loop.webm"
            )
            .is_ok()
        );
        assert!(validate_allowed_download_url("http://w.wallhaven.cc/full/9d/a.jpg").is_err());
        assert!(validate_allowed_download_url("https://evil.example.com/payload.exe").is_err());
    }

    #[test]
    fn parses_wallhaven_nasa_and_wikimedia_payloads() {
        let installed = BTreeSet::new();

        let wh = serde_json::json!({
            "data": [{
                "id": "ab12cd",
                "url": "https://wallhaven.cc/w/ab12cd",
                "path": "https://w.wallhaven.cc/full/ab/wallhaven-ab12cd.png",
                "resolution": "3840x2160",
                "category": "general",
                "views": 1200,
                "favorites": 340,
                "file_size": 4_200_000,
                "thumbs": { "large": "https://th.wallhaven.cc/lg/ab/ab12cd.jpg" }
            }],
            "meta": { "current_page": 1, "last_page": 5, "total": 120 }
        });
        let wh_res = parse_wallhaven_response(&wh, 1, &installed).unwrap();
        assert_eq!(wh_res.items.len(), 1);
        assert_eq!(wh_res.items[0].id, "wh-ab12cd");
        assert_eq!(wh_res.items[0].resolution.as_deref(), Some("3840 x 2160"));
        assert_eq!(wh_res.total_pages, 5);

        let nasa = serde_json::json!({
            "collection": {
                "metadata": { "total_hits": 48 },
                "items": [{
                    "data": [{
                        "nasa_id": "GSFC_Earth_01",
                        "title": "Earth Horizon Orbit",
                        "description": "<p>HD Earth orbital loop.</p>",
                        "center": "GSFC",
                        "keywords": ["Earth", "Orbit"]
                    }],
                    "links": [{ "rel": "preview", "href": "https://images-assets.nasa.gov/video/GSFC_Earth_01/GSFC_Earth_01~thumb.jpg" }]
                }]
            }
        });
        let nasa_res = parse_nasa_response(&nasa, 1, &installed).unwrap();
        assert_eq!(nasa_res.items.len(), 1);
        assert_eq!(nasa_res.items[0].wallpaper_type, "Video");
        assert_eq!(nasa_res.items[0].license, "Public Domain (NASA)");
        assert_eq!(nasa_res.total_pages, 2);

        let wm = serde_json::json!({
            "query": {
                "pages": {
                    "10": {
                        "title": "File:Ocean_Wave_Loop.webm",
                        "imageinfo": [{
                            "url": "https://upload.wikimedia.org/wikipedia/commons/a/ab/Ocean_Wave_Loop.webm",
                            "thumburl": "https://upload.wikimedia.org/wikipedia/commons/thumb/a/ab/Ocean_Wave_Loop.webm/480px.jpg",
                            "descriptionurl": "https://commons.wikimedia.org/wiki/File:Ocean_Wave_Loop.webm",
                            "mime": "video/webm",
                            "width": 1920,
                            "height": 1080,
                            "size": 5_000_000,
                            "extmetadata": {
                                "LicenseShortName": { "value": "CC0" },
                                "Artist": { "value": "<a href='#'>Jane Doe</a>" },
                                "ImageDescription": { "value": "Seamless ocean wave" }
                            }
                        }]
                    }
                }
            }
        });
        let wm_res = parse_wikimedia_response(&wm, 1, &installed).unwrap();
        assert_eq!(wm_res.items.len(), 1);
        assert_eq!(wm_res.items[0].title, "Ocean Wave Loop");
        assert_eq!(wm_res.items[0].author, "Jane Doe");
        assert_eq!(wm_res.items[0].license, "CC0");

        let (nasa_host, nasa_path) = split_https_url(
            "https://images-assets.nasa.gov/video/Artemis I Stacking/Artemis I~medium.mp4",
        )
        .unwrap();
        assert_eq!(nasa_host, "images-assets.nasa.gov");
        assert_eq!(
            nasa_path,
            "/video/Artemis%20I%20Stacking/Artemis%20I~medium.mp4"
        );
    }

    #[test]
    fn parses_pexels_and_pixabay_video_payloads() {
        let installed = BTreeSet::new();
        let pexels = serde_json::json!({
            "total_results": 50,
            "per_page": 24,
            "videos": [{
                "id": 771122,
                "duration": 12,
                "url": "https://www.pexels.com/video/ocean-771122/",
                "image": "https://images.pexels.com/videos/771122/free-video-771122.jpg",
                "user": { "name": "Alex" },
                "video_files": [
                    { "file_type": "video/mp4", "width": 1920, "height": 1080, "link": "https://videos.pexels.com/video-files/771122/hd.mp4" },
                    { "file_type": "video/mp4", "width": 3840, "height": 2160, "link": "https://videos.pexels.com/video-files/771122/uhd_4k.mp4" }
                ]
            }]
        });
        let px_res = parse_pexels_json(&pexels.to_string(), 1, &installed).unwrap();
        assert_eq!(px_res.items.len(), 1);
        assert_eq!(px_res.items[0].resolution.as_deref(), Some("3840 x 2160"));
        assert!(px_res.items[0].download_url.ends_with("uhd_4k.mp4"));

        let pixabay = serde_json::json!({
            "totalHits": 24,
            "hits": [{
                "id": 5544,
                "tags": "nebula, space, loop",
                "user": "Creator",
                "pageURL": "https://pixabay.com/videos/id-5544/",
                "videos": {
                    "large": {
                        "url": "https://cdn.pixabay.com/video/2026/01/01/5544_large.mp4",
                        "width": 3840,
                        "height": 2160,
                        "size": 12_345_678,
                        "thumbnail": "https://i.vimeocdn.com/video/5544_640x360.jpg"
                    }
                }
            }]
        });
        let pb_res = parse_pixabay_json(&pixabay.to_string(), 1, &installed).unwrap();
        assert_eq!(pb_res.items.len(), 1);
        assert_eq!(pb_res.items[0].id, "pb-5544");
        assert_eq!(pb_res.items[0].resolution.as_deref(), Some("3840 x 2160"));
    }

    #[test]
    fn validates_direct_media_urls_and_blocks_private_hosts() {
        assert!(validate_direct_media_url("https://example.com/loop-4k.mp4").is_ok());
        assert!(validate_direct_media_url("https://cdn.example.org/bg.webm?token=1").is_ok());
        assert!(validate_direct_media_url("http://example.com/loop.mp4").is_err());
        assert!(validate_direct_media_url("https://127.0.0.1/loop.mp4").is_err());
        assert!(validate_direct_media_url("https://localhost/loop.mp4").is_err());
        assert!(validate_direct_media_url("https://192.168.1.5/loop.mp4").is_err());
        assert!(validate_direct_media_url("https://example.com/page.html").is_err());
    }

    #[test]
    fn extracts_local_workshop_video_to_standalone_folder() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let base = std::env::temp_dir().join(format!("rustify_extract_vid_{unique}"));
        let src = base.join("ws").join("12345");
        let dst_root = base.join("downloads");
        fs::create_dir_all(&src).unwrap();
        fs::write(
            src.join("project.json"),
            r#"{"title":"Neon Rain","type":"video","file":"loop.mp4","preview":"preview.jpg","workshopid":"12345"}"#,
        )
        .unwrap();
        fs::write(src.join("loop.mp4"), b"fakemp4bytes").unwrap();
        fs::write(src.join("preview.jpg"), b"fakejpgbytes").unwrap();

        let (out_dir, title) = extract_local_workshop_video_into(&src, &dst_root).unwrap();
        assert_eq!(title, "Neon Rain");
        assert!(out_dir.join("loop.mp4").is_file());
        assert!(out_dir.join("preview.jpg").is_file());
        assert!(out_dir.join("project.json").is_file());
        let proj = rustify_scene::WallpaperProject::load_from_dir(&out_dir).unwrap();
        assert_eq!(proj.title, "Neon Rain");
        assert_eq!(proj.wallpaper_type(), rustify_scene::WallpaperType::Video);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn parses_youtube_urls_and_creates_low_ram_embed_wallpaper() {
        assert_eq!(
            parse_youtube_video_id("https://www.youtube.com/watch?v=dQw4w9WgXcQ").as_deref(),
            Some("dQw4w9WgXcQ")
        );
        assert_eq!(
            parse_youtube_video_id("https://youtu.be/dQw4w9WgXcQ?t=10").as_deref(),
            Some("dQw4w9WgXcQ")
        );
        assert_eq!(
            parse_youtube_video_id("https://www.youtube.com/shorts/dQw4w9WgXcQ").as_deref(),
            Some("dQw4w9WgXcQ")
        );
        assert_eq!(
            parse_youtube_video_id("https://www.youtube.com/live/dQw4w9WgXcQ").as_deref(),
            Some("dQw4w9WgXcQ")
        );
        assert_eq!(
            parse_youtube_video_id("https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ").as_deref(),
            Some("dQw4w9WgXcQ")
        );
        assert!(parse_youtube_video_id("https://www.youtube.com/watch?v=bad").is_none());
        assert!(parse_youtube_video_id("https://evil.example.com/watch?v=dQw4w9WgXcQ").is_none());
        assert!(is_youtube_url("https://youtu.be/dQw4w9WgXcQ"));
        assert!(!is_youtube_url("https://example.com/loop.mp4"));

        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dst_root = std::env::temp_dir().join(format!("rustify_yt_embed_{unique}"));
        let (dir, title) = create_youtube_embed_wallpaper_into(
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            Some("4K Space Live"),
            &dst_root,
            false,
        )
        .unwrap();
        assert_eq!(title, "4K Space Live");
        let html = fs::read_to_string(dir.join("index.html")).unwrap();
        assert!(html.contains("youtube-nocookie.com"));
        assert!(html.contains("highres"));
        assert!(html.contains("__rustifyOnMuted"));
        assert!(html.contains("setPaused"));
        let proj = rustify_scene::WallpaperProject::load_from_dir(&dir).unwrap();
        assert_eq!(proj.wallpaper_type(), rustify_scene::WallpaperType::Web);

        let _ = fs::remove_dir_all(&dst_root);
    }
}
