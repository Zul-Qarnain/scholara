//! Shared update checking for every Scholara shell (desktop + CLI).
//!
//! One implementation, no UI dependencies, so the desktop app and the
//! `scholara` CLI can never drift on what "newer" means or which asset
//! belongs to this machine:
//!
//! * **Source.** The GitHub Releases API for `Zul-Qarnain/scholara`
//!   (`/repos/{repo}/releases`). Drafts are ignored.
//! * **Channel.** A prerelease build (e.g. `0.1.0-alpha.9`) is offered
//!   newer prereleases *and* stable releases, so `alpha.10` reaches
//!   `alpha.9` users. A stable build is only offered stable releases —
//!   it never gets nagged onto an alpha.
//! * **Never silent.** Nothing here installs on its own. Callers ask
//!   first (banner button, CLI prompt/`--yes`); replace-in-place keeps
//!   a timestamped backup of the old binary next to it.
//! * **Verified.** Downloads are checked against the API's size and
//!   `sha256:` digest when GitHub provides them; a mismatch deletes
//!   the download and installs nothing.
//! * **Offline-safe.** A failed check is a plain error string, never a
//!   crash. Automatic checks run at most once a day
//!   ([`due_for_auto_check`], persisted in `settings.json`).
//!
//! Preferences live in the device-local `settings.json` under
//! `updates` (see [`UpdatePrefs`]): checking is **on by default** —
//! one GET to GitHub at most once a day — and turning it off is one
//! toggle in Settings or one edit of `"check": false`. Manual checks
//! always work, even with automatic checks off.

use std::cmp::Ordering;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::Digest;

/// The repo whose releases are the update source.
pub const REPO: &str = "Zul-Qarnain/scholara";

/// Seconds between automatic checks: at most once a day.
pub const AUTO_CHECK_INTERVAL_SECS: i64 = 24 * 60 * 60;

// ---------------------------------------------------------------------
// Versions
// ---------------------------------------------------------------------

/// Is `candidate` a strictly newer version than `current`?
///
/// Tags carry a leading `v`; versions compare by semver precedence
/// (numeric core, then prerelease rules: a release outranks its own
/// prereleases, numeric identifiers compare numerically — so
/// `0.1.0-alpha.10` > `0.1.0-alpha.9` — and sort below alphanumeric
/// ones). Build metadata is ignored.
#[must_use]
pub fn is_newer(candidate: &str, current: &str) -> bool {
    compare_versions(candidate, current) == Ordering::Greater
}

/// Semver precedence for `vMAJOR.MINOR.PATCH[-prerelease][+build]`.
#[must_use]
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let (core_a, pre_a) = split_version(a);
    let (core_b, pre_b) = split_version(b);
    for i in 0..3 {
        let ord = core_a[i].cmp(&core_b[i]);
        if ord != Ordering::Equal {
            return ord;
        }
    }
    match (pre_a, pre_b) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(x), Some(y)) => compare_prerelease(x, y),
    }
}

/// Does this version carry a prerelease suffix (`-alpha.9`, `-rc.1`)?
#[must_use]
pub fn is_prerelease_version(version: &str) -> bool {
    split_version(version).1.is_some()
}

/// Tag equality ignoring a leading `v` (dismissal memory must not be
/// defeated by a tag-format drift between releases).
#[must_use]
pub fn same_version(a: &str, b: &str) -> bool {
    fn strip_v(s: &str) -> &str {
        s.trim().strip_prefix('v').unwrap_or_else(|| s.trim())
    }
    strip_v(a) == strip_v(b)
}

fn split_version(v: &str) -> ([u64; 3], Option<&str>) {
    let v = v.trim().strip_prefix('v').unwrap_or_else(|| v.trim());
    let v = v.split('+').next().unwrap_or(v);
    let (core, pre) = match v.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (v, None),
    };
    let mut nums = [0u64; 3];
    for (i, part) in core.split('.').take(3).enumerate() {
        nums[i] = part.parse().unwrap_or(0);
    }
    (nums, pre.filter(|p| !p.is_empty()))
}

fn compare_prerelease(a: &str, b: &str) -> Ordering {
    let mut ai = a.split('.');
    let mut bi = b.split('.');
    loop {
        match (ai.next(), bi.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
                    (Ok(xn), Ok(yn)) => xn.cmp(&yn),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => x.cmp(y),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------
// Platforms and assets
// ---------------------------------------------------------------------

/// Which shell is asking: the desktop app and the CLI ship different
/// assets in the same release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallKind {
    Desktop,
    Cli,
}

/// The machine an asset must fit. `os`/`arch` use
/// `std::env::consts::{OS, ARCH}` spellings (`linux`, `windows`,
/// `macos`, `android`; `x86_64`, `aarch64`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Platform {
    pub os: String,
    pub arch: String,
    pub kind: InstallKind,
    /// Running as a Linux AppImage (the desktop form that can replace
    /// itself in place).
    pub appimage: bool,
}

impl Platform {
    #[must_use]
    pub fn current(kind: InstallKind) -> Self {
        Self {
            os: std::env::consts::OS.to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
            kind,
            appimage: kind == InstallKind::Desktop && current_appimage().is_some(),
        }
    }

    #[must_use]
    pub fn new(os: &str, arch: &str, kind: InstallKind) -> Self {
        Self {
            os: os.to_owned(),
            arch: arch.to_owned(),
            kind,
            appimage: false,
        }
    }
}

/// The running AppImage's path, when running as one.
#[must_use]
pub fn current_appimage() -> Option<PathBuf> {
    std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
}

/// Is this asset name an AppImage?
#[must_use]
pub fn is_appimage_name(name: &str) -> bool {
    name.to_lowercase().ends_with(".appimage")
}

/// One asset of a release, as the API reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetInfo {
    pub name: String,
    pub url: String,
    pub size: u64,
    /// `sha256:<hex>` digest from the API, empty when GitHub gives none.
    pub digest: String,
}

/// One release worth offering the user, with the asset matched to
/// this platform (empty asset fields when the release has none).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    /// Tag, e.g. `v0.1.0-alpha.10`.
    pub tag: String,
    /// The release page.
    pub page_url: String,
    pub prerelease: bool,
    pub asset_name: String,
    pub asset_url: String,
    pub asset_size: u64,
    pub asset_digest: String,
}

impl ReleaseInfo {
    /// The matched asset, when there is one.
    #[must_use]
    pub fn asset(&self) -> Option<AssetInfo> {
        if self.asset_name.is_empty() || self.asset_url.is_empty() {
            return None;
        }
        Some(AssetInfo {
            name: self.asset_name.clone(),
            url: self.asset_url.clone(),
            size: self.asset_size,
            digest: self.asset_digest.clone(),
        })
    }
}

/// Pick the asset for `platform` out of a release's assets.
///
/// Strict on purpose: offering a wrong-OS, wrong-arch or wrong-kind
/// file is worse than offering nothing (the release page is the
/// fallback). Release asset names today:
///
/// * desktop: `Scholara-<ver>-x86_64.AppImage`,
///   `Scholara-<ver>-windows-x64.zip`,
///   `Scholara-<ver>-macos-arm64.zip` / `-macos-x86_64.zip`
/// * CLI: `scholara-v<ver>-linux-x86_64.tar.gz`,
///   `-aarch64-unknown-linux-gnu.tar.gz`, `-windows-x86_64.zip`,
///   `-macos-aarch64.tar.gz` / `-macos-x86_64.tar.gz`,
///   `-aarch64-linux-android.tar.gz` (Termux)
#[must_use]
pub fn pick_asset<'a>(assets: &'a [AssetInfo], platform: &Platform) -> Option<&'a AssetInfo> {
    assets
        .iter()
        .find(|asset| asset_fits(&asset.name, platform))
}

fn asset_fits(name: &str, platform: &Platform) -> bool {
    let lower = name.to_lowercase();
    // Mobile packages and checksum/signature sidecars are never a
    // desktop/CLI update.
    if lower.contains("ios")
        || lower.ends_with(".apk")
        || lower.ends_with(".aab")
        || lower.ends_with(".sha256")
        || lower.ends_with(".sig")
        || lower.ends_with(".txt")
    {
        return false;
    }
    let arch_tokens: &[&str] = match platform.arch.as_str() {
        "x86_64" => &["x86_64", "x64", "amd64"],
        "aarch64" => &["aarch64", "arm64"],
        other => return lower.contains(other),
    };
    let has_arch = arch_tokens.iter().any(|t| lower.contains(t));
    // A name carrying the *other* arch is a hard no, even if some
    // token above matched by accident.
    let wrong_arch = match platform.arch.as_str() {
        "x86_64" => lower.contains("aarch64") || lower.contains("arm64"),
        "aarch64" => {
            (lower.contains("x86_64") || lower.contains("-x64")) && !lower.contains("arm64")
        }
        _ => false,
    };
    if wrong_arch {
        return false;
    }
    match (platform.kind, platform.os.as_str()) {
        (InstallKind::Desktop, "linux") => {
            name.starts_with("Scholara-") && lower.ends_with(".appimage") && has_arch
        }
        (InstallKind::Desktop, "windows") => {
            name.starts_with("Scholara-")
                && lower.contains("windows")
                && lower.ends_with(".zip")
                && has_arch
        }
        (InstallKind::Desktop, "macos") => {
            name.starts_with("Scholara-")
                && lower.contains("macos")
                && lower.ends_with(".zip")
                && has_arch
        }
        (InstallKind::Cli, "linux") => {
            name.starts_with("scholara-")
                && lower.ends_with(".tar.gz")
                && !lower.contains("android")
                && has_arch
                && lower.contains("linux")
        }
        (InstallKind::Cli, "android") => {
            name.starts_with("scholara-") && lower.contains("android") && lower.ends_with(".tar.gz")
        }
        (InstallKind::Cli, "windows") => {
            name.starts_with("scholara-")
                && lower.contains("windows")
                && lower.ends_with(".zip")
                && has_arch
        }
        (InstallKind::Cli, "macos") => {
            name.starts_with("scholara-")
                && lower.contains("macos")
                && lower.ends_with(".tar.gz")
                && has_arch
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------
// Preferences (settings.json `updates` object)
// ---------------------------------------------------------------------

/// Update preferences, shared by desktop and CLI.
///
/// Serialised into `settings.json` as the `updates` object. Every
/// field defaults, so a settings file from any older build loads:
/// checking **on** by default, easy to turn off, and installs are
/// never silent — `auto_install` is kept only so old files round-trip;
/// it is ignored (see docs/UPDATES.md).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatePrefs {
    /// Periodically (at most daily) check for a newer release.
    #[serde(default = "default_true")]
    pub check: bool,
    /// Legacy field from builds that offered silent AppImage installs.
    /// Preserved on round-trip, never acted on: updates always ask.
    #[serde(default)]
    pub auto_install: bool,
    /// The newest version the user dismissed ("Later"); not offered
    /// again until a different one appears. Empty = nothing dismissed.
    #[serde(default)]
    pub dismissed_version: String,
    /// Unix seconds of the last completed/attempted check (manual or
    /// automatic). 0 = never checked.
    #[serde(default)]
    pub last_check_unix: i64,
}

impl Default for UpdatePrefs {
    fn default() -> Self {
        Self {
            check: true,
            auto_install: false,
            dismissed_version: String::new(),
            last_check_unix: 0,
        }
    }
}

fn default_true() -> bool {
    true
}

/// Unix seconds now (0 if the clock is before the epoch).
#[must_use]
pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs().min(i64::MAX as u64) as i64)
        .unwrap_or(0)
}

/// Is an automatic check due? On, and at least a day since the last
/// check. A clock set backwards only delays the next check, which is
/// the safe direction.
#[must_use]
pub fn due_for_auto_check(prefs: &UpdatePrefs, now: i64) -> bool {
    prefs.check
        && (prefs.last_check_unix <= 0
            || now.saturating_sub(prefs.last_check_unix) >= AUTO_CHECK_INTERVAL_SECS)
}

/// Read the update preferences from a settings file. Missing or
/// unreadable file = defaults (preferences never block startup);
/// unknown keys elsewhere in the file are untouched.
#[must_use]
pub fn load_update_prefs(path: &Path) -> UpdatePrefs {
    let Ok(document) = crate::settings_file::load_settings_value(path) else {
        return UpdatePrefs::default();
    };
    document
        .get("updates")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

/// Write the update preferences into a settings file, preserving
/// every other key (theme, group, anything a newer shell added) and
/// unknown keys inside `updates` itself.
pub fn save_update_prefs(path: &Path, prefs: &UpdatePrefs) -> Result<(), String> {
    let mut document =
        crate::settings_file::load_settings_value(path).map_err(|e| e.to_string())?;
    let typed = serde_json::to_value(prefs).map_err(|e| e.to_string())?;
    if let (Some(document), Some(typed)) = (document.as_object_mut(), typed.as_object()) {
        let updates = document
            .entry("updates".to_owned())
            .or_insert_with(|| serde_json::Value::Object(Default::default()));
        if !updates.is_object() {
            *updates = serde_json::Value::Object(Default::default());
        }
        if let Some(updates) = updates.as_object_mut() {
            for (key, value) in typed {
                updates.insert(key.clone(), value.clone());
            }
        }
    }
    crate::settings_file::save_settings_value(path, &document).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------
// Fetching
// ---------------------------------------------------------------------

/// Parse a GitHub `/releases` response body and choose the newest
/// release this build should be offered (channel rules above), with
/// the asset for `platform`. Pure — fixture-tested, no network.
#[must_use]
pub fn parse_releases(
    body: &serde_json::Value,
    current_version: &str,
    platform: &Platform,
) -> Option<ReleaseInfo> {
    let releases = body.as_array()?;
    let current_is_prerelease = is_prerelease_version(current_version);
    let mut best: Option<ReleaseInfo> = None;
    for release in releases {
        if release["draft"].as_bool().unwrap_or(false) {
            continue;
        }
        let tag = release["tag_name"].as_str().unwrap_or_default();
        if tag.is_empty() {
            continue;
        }
        let prerelease =
            release["prerelease"].as_bool().unwrap_or(false) || is_prerelease_version(tag);
        if prerelease && !current_is_prerelease {
            continue;
        }
        let assets: Vec<AssetInfo> = release["assets"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|a| AssetInfo {
                        name: a["name"].as_str().unwrap_or_default().to_owned(),
                        url: a["browser_download_url"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned(),
                        size: a["size"].as_u64().unwrap_or(0),
                        digest: a["digest"].as_str().unwrap_or_default().to_owned(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let picked = pick_asset(&assets, platform);
        let info = ReleaseInfo {
            tag: tag.to_owned(),
            page_url: release["html_url"].as_str().unwrap_or_default().to_owned(),
            prerelease,
            asset_name: picked.map(|a| a.name.clone()).unwrap_or_default(),
            asset_url: picked.map(|a| a.url.clone()).unwrap_or_default(),
            asset_size: picked.map(|a| a.size).unwrap_or(0),
            asset_digest: picked.map(|a| a.digest.clone()).unwrap_or_default(),
        };
        let better = match &best {
            None => true,
            Some(current_best) => {
                compare_versions(&info.tag, &current_best.tag) == Ordering::Greater
            }
        };
        if better {
            best = Some(info);
        }
    }
    best
}

fn http_client(timeout_secs: u64) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(concat!("Scholara/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .connect_timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())
}

fn friendly_network_error(e: &reqwest::Error) -> String {
    if e.is_connect() || e.is_timeout() {
        "could not reach GitHub — are you offline?".to_owned()
    } else {
        e.to_string()
    }
}

/// Fetch the newest release this build should be offered, if any.
///
/// `None` means GitHub has no release on this build's channel yet — a
/// normal state, not an error. Offline/rate-limit/parse failures are
/// errors the caller may surface; nothing here panics.
pub async fn fetch_newest(
    current_version: &str,
    platform: &Platform,
) -> Result<Option<ReleaseInfo>, String> {
    let client = http_client(30)?;
    let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=30");
    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| friendly_network_error(&e))?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !resp.status().is_success() {
        let status = resp.status();
        let hint = if status == reqwest::StatusCode::FORBIDDEN
            || status == reqwest::StatusCode::TOO_MANY_REQUESTS
        {
            " (GitHub rate limit — try again later)"
        } else {
            ""
        };
        return Err(format!("update check failed: HTTP {status}{hint}"));
    }
    let body: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    Ok(parse_releases(&body, current_version, platform))
}

/// [`fetch_newest`] on a small current-thread runtime, for shells
/// whose executor is not Tokio (the desktop app).
pub fn fetch_newest_blocking(
    current_version: &str,
    platform: &Platform,
) -> Result<Option<ReleaseInfo>, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(fetch_newest(current_version, platform))
}

// ---------------------------------------------------------------------
// Downloading and installing
// ---------------------------------------------------------------------

/// Where update downloads go: `~/Downloads` when it exists, else a
/// per-user cache folder (`~/.cache/scholara/updates` and platform
/// equivalents). Created on demand by the download itself.
#[must_use]
pub fn downloads_dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    if let Some(home) = &home {
        let downloads = home.join("Downloads");
        if downloads.is_dir() {
            return downloads;
        }
    }
    #[cfg(windows)]
    let cache = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let cache = home.as_ref().map(|h| h.join("Library").join("Caches"));
    #[cfg(not(any(windows, target_os = "macos")))]
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(|| home.as_ref().map(|h| h.join(".cache")));
    cache
        .unwrap_or_else(|| PathBuf::from("."))
        .join("scholara")
        .join("updates")
}

/// SHA-256 of `bytes`, lowercase hex.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Verify a downloaded file against the API's size and digest.
/// Empty/zero expectations are skipped (GitHub does not always
/// provide a digest); a present-but-wrong one is a hard error.
pub fn verify_file(path: &Path, expected_size: u64, expected_digest: &str) -> Result<(), String> {
    let mut file =
        std::fs::File::open(path).map_err(|e| format!("could not read the download: {e}"))?;
    let mut hasher = sha2::Sha256::new();
    let mut total: u64 = 0;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("could not read the download: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    if expected_size > 0 && total != expected_size {
        return Err(format!(
            "download incomplete: got {total} bytes, expected {expected_size}"
        ));
    }
    if let Some(want) = expected_digest.strip_prefix("sha256:") {
        let got: String = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if !got.eq_ignore_ascii_case(want.trim()) {
            return Err("download digest mismatch — refusing to install".to_owned());
        }
    }
    Ok(())
}

/// Download `asset` into `dest_dir`, verified. Streams to a temp
/// sibling file (never whole in RAM), verifies size + digest, then
/// renames into place — a crash or mismatch leaves no partial file
/// under the asset's real name.
pub async fn download_asset(asset: &AssetInfo, dest_dir: &Path) -> Result<PathBuf, String> {
    use tokio::io::AsyncWriteExt;

    let file_name = Path::new(&asset.name)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .ok_or_else(|| format!("bad asset name {:?}", asset.name))?;
    tokio::fs::create_dir_all(dest_dir)
        .await
        .map_err(|e| format!("could not create {}: {e}", dest_dir.display()))?;
    let dest = dest_dir.join(&file_name);
    let tmp = dest_dir.join(format!(".{file_name}.download-{}", std::process::id()));
    let result = async {
        let client = http_client(600)?;
        let mut resp = client
            .get(&asset.url)
            .send()
            .await
            .map_err(|e| friendly_network_error(&e))?;
        if !resp.status().is_success() {
            return Err(format!("download failed: HTTP {}", resp.status()));
        }
        let mut file = tokio::fs::File::create(&tmp)
            .await
            .map_err(|e| format!("could not create the download file: {e}"))?;
        let mut hasher = sha2::Sha256::new();
        let mut total: u64 = 0;
        while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
            hasher.update(&chunk);
            file.write_all(&chunk)
                .await
                .map_err(|e| format!("could not write the download: {e}"))?;
            total += chunk.len() as u64;
        }
        file.sync_all()
            .await
            .map_err(|e| format!("could not flush the download: {e}"))?;
        if asset.size > 0 && total != asset.size {
            return Err(format!(
                "download incomplete: got {total} bytes, expected {}",
                asset.size
            ));
        }
        if let Some(want) = asset.digest.strip_prefix("sha256:") {
            let got: String = hasher
                .finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            if !got.eq_ignore_ascii_case(want.trim()) {
                return Err("download digest mismatch — refusing to install".to_owned());
            }
        }
        Ok(())
    }
    .await;
    if let Err(e) = result {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e);
    }
    #[cfg(unix)]
    if is_appimage_name(&file_name) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755));
    }
    tokio::fs::rename(&tmp, &dest).await.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("could not move the download into place: {e}")
    })?;
    Ok(dest)
}

/// [`download_asset`] on a small current-thread runtime.
pub fn download_asset_blocking(asset: &AssetInfo, dest_dir: &Path) -> Result<PathBuf, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(download_asset(asset, dest_dir))
}

/// Replace `target` with `new_file`, keeping a timestamped backup of
/// the old file beside it (`<name>.bak-<unix>`). Returns the backup
/// path. Callers must have the user's explicit consent first — this
/// is the point of no return, and it is never called silently.
///
/// On Windows a running `.exe` cannot be overwritten but can be
/// renamed, so the old file is moved aside first and moved back if
/// the new one cannot land.
pub fn replace_with_backup(new_file: &Path, target: &Path) -> Result<PathBuf, String> {
    let backup = {
        let mut name = target.as_os_str().to_owned();
        name.push(format!(".bak-{}", now_unix()));
        PathBuf::from(name)
    };
    #[cfg(windows)]
    {
        if target.exists() {
            std::fs::rename(target, &backup)
                .map_err(|e| format!("could not back up {}: {e}", target.display()))?;
        }
        match move_file(new_file, target) {
            Ok(()) => Ok(backup),
            Err(e) => {
                if backup.exists() && !target.exists() {
                    let _ = std::fs::rename(&backup, target);
                }
                Err(e)
            }
        }
    }
    #[cfg(not(windows))]
    {
        if target.exists() {
            std::fs::copy(target, &backup)
                .map_err(|e| format!("could not back up {}: {e}", target.display()))?;
        }
        move_file(new_file, target)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(target, std::fs::Permissions::from_mode(0o755));
        }
        Ok(backup)
    }
}

fn move_file(from: &Path, to: &Path) -> Result<(), String> {
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(_) => {
            // Cross-device (download in ~/Downloads, binary elsewhere).
            std::fs::copy(from, to)
                .map_err(|e| format!("could not replace {}: {e}", to.display()))?;
            let _ = std::fs::remove_file(from);
            Ok(())
        }
    }
}

/// Extract the `scholara` CLI binary from a downloaded release
/// archive (`.tar.gz` or `.zip`) into `dest_dir`, returning its path.
/// Only the one binary is extracted; archive entry names are never
/// trusted as paths.
pub fn extract_cli_binary(archive: &Path, dest_dir: &Path) -> Result<PathBuf, String> {
    let wanted: &[&str] = &["scholara", "scholara.exe"];
    let lower = archive.to_string_lossy().to_lowercase();
    let (entry_name, bytes) = if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        extract_from_tar_gz(archive, wanted)?
    } else if lower.ends_with(".zip") {
        extract_from_zip(archive, wanted)?
    } else {
        return Err(format!(
            "do not know how to unpack {} — unpack it by hand",
            archive.display()
        ));
    };
    std::fs::create_dir_all(dest_dir)
        .map_err(|e| format!("could not create {}: {e}", dest_dir.display()))?;
    let dest = dest_dir.join(format!("{entry_name}.new-{}", std::process::id()));
    let mut file =
        std::fs::File::create(&dest).map_err(|e| format!("could not write the new binary: {e}"))?;
    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("could not write the new binary: {e}"))?;
    drop(file);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755));
    }
    Ok(dest)
}

fn extract_from_zip(archive: &Path, wanted: &[&str]) -> Result<(String, Vec<u8>), String> {
    let file =
        std::fs::File::open(archive).map_err(|e| format!("could not open the archive: {e}"))?;
    let mut zip =
        zip::ZipArchive::new(file).map_err(|e| format!("could not read the archive: {e}"))?;
    for i in 0..zip.len() {
        let mut entry = zip
            .by_index(i)
            .map_err(|e| format!("could not read the archive: {e}"))?;
        let entry_name = entry
            .name()
            .map_err(|e| format!("could not read the archive: {e}"))?;
        let base = entry_name
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_owned();
        if wanted.contains(&base.as_str()) && entry.is_file() {
            let mut bytes = Vec::new();
            entry
                .read_to_end(&mut bytes)
                .map_err(|e| format!("could not extract {base}: {e}"))?;
            return Ok((base, bytes));
        }
    }
    Err("the archive does not contain a scholara binary".to_owned())
}

/// Minimal ustar reader: enough for our own release tarballs (regular
/// files, optional GNU long names), nothing more. Entry data is
/// returned in memory — the CLI binary is a few megabytes.
fn extract_from_tar_gz(archive: &Path, wanted: &[&str]) -> Result<(String, Vec<u8>), String> {
    let file =
        std::fs::File::open(archive).map_err(|e| format!("could not open the archive: {e}"))?;
    let mut tar = Vec::new();
    flate2::read::GzDecoder::new(file)
        .read_to_end(&mut tar)
        .map_err(|e| format!("could not decompress the archive: {e}"))?;
    let mut offset = 0usize;
    let mut long_name: Option<String> = None;
    while offset + 512 <= tar.len() {
        let header = &tar[offset..offset + 512];
        if header.iter().all(|b| *b == 0) {
            break; // end-of-archive marker
        }
        let field = |range: std::ops::Range<usize>| -> String {
            let raw = &header[range];
            let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
            String::from_utf8_lossy(&raw[..end]).trim().to_owned()
        };
        let size_text = field(124..136);
        let size = usize::from_str_radix(size_text.trim_start_matches('0'), 8).unwrap_or(0);
        let typeflag = header[156];
        let prefix = field(345..500);
        let name = match long_name.take() {
            Some(long) => long,
            None if !prefix.is_empty() => format!("{prefix}/{}", field(0..100)),
            None => field(0..100),
        };
        let data_start = offset + 512;
        let data_end = data_start.saturating_add(size).min(tar.len());
        let data = &tar[data_start..data_end];
        match typeflag {
            b'L' => {
                // GNU long name: data names the next entry.
                long_name = Some(
                    String::from_utf8_lossy(data)
                        .trim_end_matches('\0')
                        .trim()
                        .to_owned(),
                );
            }
            b'0' | 0 => {
                let base = name.rsplit('/').next().unwrap_or_default().to_owned();
                if wanted.contains(&base.as_str()) {
                    return Ok((base, data.to_vec()));
                }
            }
            _ => {}
        }
        // Entries are padded to a 512-byte boundary.
        offset = data_start + size.div_ceil(512) * 512;
    }
    Err("the archive does not contain a scholara binary".to_owned())
}

/// What the user should do with a downloaded asset that could not (or
/// should not) replace anything automatically.
#[must_use]
pub fn install_instructions(platform: &Platform, downloaded: &Path) -> String {
    let path = downloaded.display();
    match (platform.kind, platform.os.as_str()) {
        (InstallKind::Desktop, "linux") => format!(
            "Downloaded to {path}. Make it executable (chmod +x) and run it, \
             or replace your current AppImage with it."
        ),
        (InstallKind::Desktop, "windows") => format!(
            "Downloaded to {path}. Quit Scholara, unzip it, and run the new \
             Scholara from the unzipped folder (replace your old folder)."
        ),
        (InstallKind::Desktop, "macos") => format!(
            "Downloaded to {path}. Quit Scholara, unzip it, and move the new \
             Scholara.app into Applications, replacing the old one."
        ),
        (InstallKind::Cli, _) => format!(
            "Downloaded to {path}. Unpack it and put the new `scholara` \
             binary where the old one lives."
        ),
        _ => format!("Downloaded to {path}."),
    }
}

/// Open a URL in the user's browser (best effort).
pub fn open_url(url: &str) {
    let cmd: (&str, Vec<&str>) = if cfg!(target_os = "windows") {
        ("cmd", vec!["/C", "start", "", url])
    } else if cfg!(target_os = "macos") {
        ("open", vec![url])
    } else {
        ("xdg-open", vec![url])
    };
    let _ = std::process::Command::new(cmd.0).args(&cmd.1).spawn();
}

/// Reveal a downloaded file in the file manager (best effort);
/// falls back to opening its folder.
pub fn reveal_path(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        let arg = format!("/select,{}", path.display());
        if std::process::Command::new("explorer")
            .arg(&arg)
            .spawn()
            .is_ok()
        {
            return;
        }
    }
    #[cfg(target_os = "macos")]
    {
        if std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn()
            .is_ok()
        {
            return;
        }
    }
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    open_url(&dir.to_string_lossy());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(name: &str) -> AssetInfo {
        AssetInfo {
            name: name.to_owned(),
            url: format!("https://example.test/{name}"),
            size: 1,
            digest: String::new(),
        }
    }

    /// Every asset a real release carries (fake names/URLs).
    fn release_assets() -> Vec<AssetInfo> {
        [
            "Scholara-0.1.0-alpha.10-x86_64.AppImage",
            "Scholara-0.1.0-alpha.10-windows-x64.zip",
            "Scholara-0.1.0-alpha.10-macos-arm64.zip",
            "Scholara-0.1.0-alpha.10-macos-x86_64.zip",
            "Scholara-ios-simulator-v0.1.0-alpha.10.zip",
            "scholara-v0.1.0-alpha.10-linux-x86_64.tar.gz",
            "scholara-v0.1.0-alpha.10-aarch64-unknown-linux-gnu.tar.gz",
            "scholara-v0.1.0-alpha.10-windows-x86_64.zip",
            "scholara-v0.1.0-alpha.10-macos-aarch64.tar.gz",
            "scholara-v0.1.0-alpha.10-macos-x86_64.tar.gz",
            "scholara-v0.1.0-alpha.10-aarch64-linux-android.tar.gz",
            "scholara-v0.1.0-alpha.10-linux-x86_64.tar.gz.sha256",
        ]
        .iter()
        .map(|n| asset(n))
        .collect()
    }

    #[test]
    fn alpha_versions_compare_numerically() {
        assert!(is_newer("v0.1.0-alpha.10", "0.1.0-alpha.9"));
        assert!(!is_newer("v0.1.0-alpha.9", "0.1.0-alpha.10"));
        assert!(is_newer("v0.1.0", "0.1.0-alpha.10"));
        assert!(!is_newer("v0.1.0-alpha.10", "0.1.0"));
        assert!(is_newer("1.10.0", "1.9.9"));
        assert_eq!(compare_versions("v1.2.3", "1.2.3"), Ordering::Equal);
        assert_eq!(compare_versions("1.2.3+build5", "v1.2.3"), Ordering::Equal);
        assert!(is_newer("1.0.0-rc.1", "1.0.0-beta.11"));
        assert!(is_newer("1.0.0-alpha.beta", "1.0.0-alpha.1"));
        assert!(same_version("v0.1.0-alpha.10", "0.1.0-alpha.10"));
        assert!(is_prerelease_version("0.1.0-alpha.9"));
        assert!(!is_prerelease_version("v0.1.0"));
    }

    #[test]
    fn pick_asset_matches_every_platform() {
        let assets = release_assets();
        let cases = [
            (
                Platform::new("linux", "x86_64", InstallKind::Desktop),
                "Scholara-0.1.0-alpha.10-x86_64.AppImage",
            ),
            (
                Platform::new("windows", "x86_64", InstallKind::Desktop),
                "Scholara-0.1.0-alpha.10-windows-x64.zip",
            ),
            (
                Platform::new("macos", "aarch64", InstallKind::Desktop),
                "Scholara-0.1.0-alpha.10-macos-arm64.zip",
            ),
            (
                Platform::new("macos", "x86_64", InstallKind::Desktop),
                "Scholara-0.1.0-alpha.10-macos-x86_64.zip",
            ),
            (
                Platform::new("linux", "x86_64", InstallKind::Cli),
                "scholara-v0.1.0-alpha.10-linux-x86_64.tar.gz",
            ),
            (
                Platform::new("linux", "aarch64", InstallKind::Cli),
                "scholara-v0.1.0-alpha.10-aarch64-unknown-linux-gnu.tar.gz",
            ),
            (
                Platform::new("windows", "x86_64", InstallKind::Cli),
                "scholara-v0.1.0-alpha.10-windows-x86_64.zip",
            ),
            (
                Platform::new("macos", "aarch64", InstallKind::Cli),
                "scholara-v0.1.0-alpha.10-macos-aarch64.tar.gz",
            ),
            (
                Platform::new("macos", "x86_64", InstallKind::Cli),
                "scholara-v0.1.0-alpha.10-macos-x86_64.tar.gz",
            ),
            (
                Platform::new("android", "aarch64", InstallKind::Cli),
                "scholara-v0.1.0-alpha.10-aarch64-linux-android.tar.gz",
            ),
        ];
        for (platform, want) in cases {
            let picked = pick_asset(&assets, &platform)
                .unwrap_or_else(|| panic!("no asset for {platform:?}"));
            assert_eq!(picked.name, want, "platform {platform:?}");
        }
        // No Linux ARM64 desktop build exists: offer nothing, never
        // the x86_64 AppImage.
        assert!(
            pick_asset(
                &assets,
                &Platform::new("linux", "aarch64", InstallKind::Desktop)
            )
            .is_none()
        );
    }

    /// Fixture shaped like the GitHub `/releases` response.
    fn releases_fixture() -> serde_json::Value {
        let release = |tag: &str, prerelease: bool, draft: bool| {
            serde_json::json!({
                "tag_name": tag,
                "html_url": format!("https://example.test/releases/{tag}"),
                "prerelease": prerelease,
                "draft": draft,
                "assets": release_assets().iter().map(|a| serde_json::json!({
                    "name": a.name,
                    "browser_download_url": a.url,
                    "size": 12345,
                    "digest": "sha256:abc123",
                })).collect::<Vec<_>>(),
            })
        };
        serde_json::json!([
            release("v0.1.0-alpha.11", true, true), // draft: ignored
            release("v0.1.0-alpha.9", true, false),
            release("v0.1.0-alpha.10", true, false),
        ])
    }

    #[test]
    fn parse_releases_offers_alpha10_to_alpha9() {
        let platform = Platform::new("linux", "x86_64", InstallKind::Desktop);
        let info = parse_releases(&releases_fixture(), "0.1.0-alpha.9", &platform)
            .expect("a release is offered");
        assert_eq!(info.tag, "v0.1.0-alpha.10");
        assert!(info.prerelease);
        assert_eq!(info.asset_name, "Scholara-0.1.0-alpha.10-x86_64.AppImage");
        assert_eq!(info.asset_digest, "sha256:abc123");
        assert!(is_newer(&info.tag, "0.1.0-alpha.9"));
    }

    #[test]
    fn parse_releases_keeps_stable_builds_off_prereleases() {
        let platform = Platform::new("macos", "aarch64", InstallKind::Cli);
        // Stable current + only prereleases published: nothing offered.
        assert!(parse_releases(&releases_fixture(), "0.1.0", &platform).is_none());
        // A stable release in the list wins for everyone.
        let mut body = releases_fixture();
        body.as_array_mut().unwrap().push(serde_json::json!({
            "tag_name": "v0.2.0",
            "html_url": "https://example.test/releases/v0.2.0",
            "prerelease": false,
            "draft": false,
            "assets": [{
                "name": "scholara-v0.2.0-macos-aarch64.tar.gz",
                "browser_download_url": "https://example.test/cli.tar.gz",
                "size": 999,
                "digest": "sha256:def456",
            }],
        }));
        let info = parse_releases(&body, "0.1.0-alpha.9", &platform).expect("stable offered");
        assert_eq!(info.tag, "v0.2.0");
        assert!(!info.prerelease);
        assert_eq!(info.asset_name, "scholara-v0.2.0-macos-aarch64.tar.gz");
    }

    #[test]
    fn prefs_default_on_and_due_once_a_day() {
        let prefs = UpdatePrefs::default();
        assert!(prefs.check, "auto-check defaults on");
        assert!(due_for_auto_check(&prefs, 1_700_000_000));
        let checked = UpdatePrefs {
            last_check_unix: 1_700_000_000,
            ..prefs.clone()
        };
        assert!(!due_for_auto_check(&checked, 1_700_000_000 + 3600));
        assert!(due_for_auto_check(
            &checked,
            1_700_000_000 + AUTO_CHECK_INTERVAL_SECS
        ));
        let off = UpdatePrefs {
            check: false,
            ..prefs
        };
        assert!(!due_for_auto_check(&off, i64::MAX / 2));
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("scholara-update-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn prefs_round_trip_preserves_the_rest_of_settings() {
        let dir = temp_dir("prefs");
        let path = dir.join("settings.json");
        // A settings file from an older build: theme + old updates
        // shape (no last_check_unix), plus a key we do not know.
        std::fs::write(
            &path,
            r#"{"theme":"parchment","future_key":7,
                "updates":{"check":false,"auto_install":true,
                           "dismissed_version":"v0.1.0-alpha.9","future":1}}"#,
        )
        .unwrap();
        let prefs = load_update_prefs(&path);
        assert!(!prefs.check);
        assert!(prefs.auto_install, "legacy field still parses");
        assert_eq!(prefs.dismissed_version, "v0.1.0-alpha.9");
        assert_eq!(prefs.last_check_unix, 0, "new field defaults");

        let saved = UpdatePrefs {
            check: true,
            last_check_unix: 1_700_000_000,
            ..prefs
        };
        save_update_prefs(&path, &saved).expect("save prefs");
        assert_eq!(load_update_prefs(&path), saved);
        let document: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(document["theme"], "parchment", "theme preserved");
        assert_eq!(document["future_key"], 7, "unknown key preserved");
        assert_eq!(document["updates"]["future"], 1, "unknown update key kept");
        assert_eq!(document["updates"]["last_check_unix"], 1_700_000_000);

        // Missing file: defaults, and saving creates a valid document.
        let fresh = dir.join("fresh").join("settings.json");
        assert_eq!(load_update_prefs(&fresh), UpdatePrefs::default());
        save_update_prefs(&fresh, &UpdatePrefs::default()).expect("save fresh");
        assert_eq!(load_update_prefs(&fresh), UpdatePrefs::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn verify_file_checks_size_and_digest() {
        let dir = temp_dir("verify");
        let path = dir.join("asset.bin");
        std::fs::write(&path, b"fake update bytes").unwrap();
        let digest = format!("sha256:{}", sha256_hex(b"fake update bytes"));
        verify_file(&path, 17, &digest).expect("matching size+digest");
        verify_file(&path, 0, "").expect("no expectations, no failure");
        assert!(verify_file(&path, 18, &digest).is_err(), "size mismatch");
        assert!(
            verify_file(&path, 17, "sha256:0000").is_err(),
            "digest mismatch"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replace_with_backup_keeps_the_old_binary() {
        let dir = temp_dir("replace");
        let target = dir.join("scholara");
        let new_file = dir.join("scholara.new");
        std::fs::write(&target, b"old").unwrap();
        std::fs::write(&new_file, b"new").unwrap();
        let backup = replace_with_backup(&new_file, &target).expect("replace");
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        assert_eq!(std::fs::read(&backup).unwrap(), b"old");
        assert!(
            backup
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("scholara.bak-"),
            "backup name: {}",
            backup.display()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn tar_entry(name: &str, data: &[u8]) -> Vec<u8> {
        let mut header = [0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        let size = format!("{:011o}\0", data.len());
        header[124..124 + size.len()].copy_from_slice(size.as_bytes());
        header[156] = b'0';
        header[257..263].copy_from_slice(b"ustar\0");
        let mut out = header.to_vec();
        out.extend_from_slice(data);
        out.resize(out.len() + (512 - data.len() % 512) % 512, 0);
        out
    }

    #[test]
    fn extract_cli_binary_from_tar_gz_and_zip() {
        let dir = temp_dir("extract");
        // .tar.gz with the binary nested in a folder, like real releases.
        let mut tar = tar_entry("scholara-v9/README.md", b"fake readme");
        tar.extend(tar_entry("scholara-v9/scholara", b"fake cli binary"));
        tar.extend([0u8; 1024]);
        let archive = dir.join("scholara-v9-linux-x86_64.tar.gz");
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(&tar).unwrap();
        std::fs::write(&archive, encoder.finish().unwrap()).unwrap();
        let extracted = extract_cli_binary(&archive, &dir).expect("extract tar.gz");
        assert_eq!(std::fs::read(&extracted).unwrap(), b"fake cli binary");

        // .zip, Windows shape.
        let archive = dir.join("scholara-v9-windows-x86_64.zip");
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        writer.start_file("scholara.exe", options).unwrap();
        writer.write_all(b"fake windows cli").unwrap();
        std::fs::write(&archive, writer.finish().unwrap().into_inner()).unwrap();
        let extracted = extract_cli_binary(&archive, &dir).expect("extract zip");
        assert_eq!(std::fs::read(&extracted).unwrap(), b"fake windows cli");

        // No binary inside: a clear error, not a panic.
        let archive = dir.join("empty.tar.gz");
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder
            .write_all(&tar_entry("README.md", b"nothing here"))
            .unwrap();
        std::fs::write(&archive, encoder.finish().unwrap()).unwrap();
        assert!(extract_cli_binary(&archive, &dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
