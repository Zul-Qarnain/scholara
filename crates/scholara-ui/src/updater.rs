//! Stable-release update checks against GitHub Releases.
//!
//! The check itself is deliberately narrow:
//!
//! * **Stable only.** The endpoint is `/releases/latest`, which GitHub
//!   defines as the newest release that is *not* a pre-release. While
//!   every release is an alpha, that endpoint 404s and the app simply
//!   reports "no stable release yet" — alpha builds never nag anyone
//!   into upgrading.
//! * **Ask, or install.** What happens next is the user's setting
//!   (`updates.auto_install`): install in place when the app runs as an
//!   AppImage (the one form that can replace itself), otherwise offer
//!   the download. There is no silent restart, ever.
//! * **Off means off.** With `updates.check` disabled nothing here
//!   touches the network. Manual checks from Settings still work.
//!
//! Everything network-shaped lives here so the shell only holds the
//! resulting state; the version/asset logic is pure and unit-tested.

use std::cmp::Ordering;
use std::path::PathBuf;

/// The repo whose releases are the update source.
const REPO: &str = "Zul-Qarnain/scholara";

/// One release worth offering the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    /// Tag, e.g. `v0.2.0`.
    pub tag: String,
    /// The release page.
    pub page_url: String,
    /// The asset matched to this platform, when the release has one.
    pub asset_name: String,
    pub asset_url: String,
    pub asset_size: u64,
    /// `sha256:<hex>` digest from the API, empty when GitHub gives none.
    pub asset_digest: String,
}

/// What the shell is currently doing about updates.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum UpdateState {
    /// Nothing to show.
    #[default]
    Idle,
    /// A check is in flight.
    Checking,
    /// A newer stable release exists and awaits the user's word.
    Available(ReleaseInfo),
    /// The AppImage download/replace is running.
    Downloading,
    /// The new AppImage is on disk; a restart picks it up.
    Installed(String),
}

/// Is `candidate` a strictly newer version than `current`?
///
/// Tags carry a leading `v`; versions compare by semver precedence
/// (numeric core, then prerelease rules: a release outranks its own
/// prereleases, numeric identifiers compare numerically and sort
/// below alphanumeric ones). Build metadata is ignored.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    compare_versions(candidate, current) == Ordering::Greater
}

/// Semver precedence for `vMAJOR.MINOR.PATCH[-prerelease][+build]`.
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

/// One asset of a release, as the API reports it.
#[derive(Debug, Clone)]
pub struct AssetInfo {
    pub name: String,
    pub url: String,
    pub size: u64,
    pub digest: String,
}

/// Is this asset name an AppImage? (Case-insensitive: the worst
/// outcome of a wrong guess here is replacing the running binary
/// with a tarball, so the check is strict everywhere it matters.)
pub fn is_appimage_name(name: &str) -> bool {
    name.to_lowercase().ends_with(".appimage")
}

/// Tag equality ignoring a leading `v` (dismissal memory must not be
/// defeated by a tag-format drift between releases).
pub fn same_version(a: &str, b: &str) -> bool {
    fn strip_v(s: &str) -> &str {
        s.trim().strip_prefix('v').unwrap_or_else(|| s.trim())
    }
    strip_v(a) == strip_v(b)
}

/// Pick the asset to offer on this platform.
///
/// Running as an AppImage always prefers the AppImage (the only form
/// that can replace itself in place); otherwise the CLI bundle for
/// the host OS. `os` is a `std::env::consts::OS`-style name.
pub fn pick_asset<'a>(assets: &'a [AssetInfo], appimage: bool, os: &str) -> Option<&'a AssetInfo> {
    if appimage && let Some(a) = assets.iter().find(|a| is_appimage_name(&a.name)) {
        return Some(a);
    }
    let needle = match os {
        "windows" => "windows",
        "macos" => "macos",
        _ => "linux",
    };
    // No fallthrough to an arbitrary first asset: offering a wrong-arch
    // or wrong-kind file is worse than offering nothing.
    assets
        .iter()
        .find(|a| a.name.to_lowercase().contains(needle))
}

/// The running AppImage's path, when running as one.
pub fn current_appimage() -> Option<PathBuf> {
    std::env::var_os("APPIMAGE").map(PathBuf::from)
}

/// Fetch the newest *stable* release, if GitHub has one to offer.
///
/// `None` means "no stable release yet" (404 while only prereleases
/// exist) — a normal state, not an error. Network/parse failures are
/// errors the caller may surface.
pub async fn fetch_latest_stable() -> Result<Option<ReleaseInfo>, String> {
    let client = reqwest::Client::builder()
        .user_agent(concat!("Scholara/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(30))
        .connect_timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| e.to_string())?;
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
    let v: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
    let tag = v["tag_name"].as_str().unwrap_or_default().to_owned();
    if tag.is_empty() {
        return Ok(None);
    }
    let page_url = v["html_url"].as_str().unwrap_or_default().to_owned();
    let assets: Vec<AssetInfo> = v["assets"]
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
    let picked = pick_asset(&assets, current_appimage().is_some(), std::env::consts::OS);
    Ok(Some(ReleaseInfo {
        tag,
        page_url,
        asset_name: picked.map(|a| a.name.clone()).unwrap_or_default(),
        asset_url: picked.map(|a| a.url.clone()).unwrap_or_default(),
        asset_size: picked.map(|a| a.size).unwrap_or(0),
        asset_digest: picked.map(|a| a.digest.clone()).unwrap_or_default(),
    }))
}

/// Run the async fetch on a small current-thread runtime (GPUI's
/// background executor is not a Tokio runtime, and reqwest needs one
/// — the same pattern `save_annotation` in pdf.rs uses).
pub fn fetch_latest_stable_blocking() -> Result<Option<ReleaseInfo>, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(fetch_latest_stable())
}

/// Download an asset, verify it, and replace the running AppImage.
///
/// Streaming to a sibling `.download-<pid>` file (never whole in RAM),
/// verified against the API's size and `sha256:` digest when present,
/// fsynced, then renamed over the AppImage — a crash or mismatch at
/// any point leaves the working binary untouched and no temp behind.
/// Returns the AppImage path to relaunch.
pub fn download_and_install_blocking(
    url: &str,
    expected_size: u64,
    expected_digest: &str,
) -> Result<PathBuf, String> {
    use sha2::Digest;
    use tokio::io::AsyncWriteExt;

    let appimage = current_appimage().ok_or_else(|| "not running as an AppImage".to_string())?;
    let mut tmp_os = appimage.clone().into_os_string();
    tmp_os.push(format!(".download-{}", std::process::id()));
    let tmp = PathBuf::from(tmp_os);
    let result = (|| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        runtime.block_on(async {
            let client = reqwest::Client::builder()
                .user_agent(concat!("Scholara/", env!("CARGO_PKG_VERSION")))
                .timeout(std::time::Duration::from_secs(600))
                .connect_timeout(std::time::Duration::from_secs(10))
                .build()
                .map_err(|e| e.to_string())?;
            let mut resp = client.get(url).send().await.map_err(|e| e.to_string())?;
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
                    return Err("download digest mismatch — refusing to install".to_string());
                }
            }
            Ok(())
        })
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755));
    }
    std::fs::rename(&tmp, &appimage).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("could not replace the AppImage: {e}")
    })?;
    Ok(appimage)
}

/// Relaunch the (just replaced) AppImage with our own arguments, in
/// its own process group so quitting this instance cannot kill it.
pub fn restart_appimage(path: &std::path::Path) -> Result<(), String> {
    let mut cmd = std::process::Command::new(path);
    cmd.args(std::env::args().skip(1));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("could not relaunch: {e}"))
}

/// Open a URL in the user's browser.
pub fn open_url(url: &str) {
    let cmd = if cfg!(target_os = "windows") {
        ("cmd", vec!["/C", "start", "", url])
    } else if cfg!(target_os = "macos") {
        ("open", vec![url])
    } else {
        ("xdg-open", vec![url])
    };
    let _ = std::process::Command::new(cmd.0).args(&cmd.1).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_outranks_its_prereleases() {
        assert!(is_newer("v0.1.0", "0.1.0-alpha.2"));
        assert!(is_newer("v0.2.0", "0.1.0-alpha.2"));
        assert!(!is_newer("v0.1.0-alpha.2", "0.1.0"));
        assert!(!is_newer("v0.1.0-alpha.2", "0.1.0-alpha.2"));
    }

    #[test]
    fn core_numbers_compare_numerically() {
        assert!(is_newer("1.10.0", "1.9.9"));
        assert!(!is_newer("1.9.9", "v1.10.0"));
        assert!(is_newer("2.0.0-alpha.1", "1.9.9"));
        assert_eq!(compare_versions("v1.2.3", "1.2.3"), Ordering::Equal);
        assert_eq!(compare_versions("1.2.3+build5", "v1.2.3"), Ordering::Equal);
    }

    #[test]
    fn prerelease_identifiers_follow_semver_precedence() {
        assert!(is_newer("1.0.0-alpha.10", "1.0.0-alpha.2"));
        assert!(is_newer("1.0.0-alpha.1", "1.0.0-alpha"));
        assert!(is_newer("1.0.0-beta", "1.0.0-alpha.1"));
        assert!(is_newer("1.0.0-rc.1", "1.0.0-beta.11"));
        // Numeric identifiers sort below alphanumeric ones.
        assert!(is_newer("1.0.0-alpha.beta", "1.0.0-alpha.1"));
    }

    fn asset(name: &str) -> AssetInfo {
        AssetInfo {
            name: name.to_owned(),
            url: format!("https://example.test/{name}"),
            size: 1,
            digest: String::new(),
        }
    }

    #[test]
    fn pick_asset_prefers_appimage_when_running_as_one() {
        let assets = vec![
            asset("scholara-v0.2.0-linux-x86_64.tar.gz"),
            asset("Scholara-0.2.0-x86_64.AppImage"),
            asset("scholara-v0.2.0-windows-x86_64.zip"),
        ];
        let picked = pick_asset(&assets, true, "linux").unwrap();
        assert!(picked.name.ends_with(".AppImage"));
        let picked = pick_asset(&assets, false, "windows").unwrap();
        assert!(picked.name.contains("windows"));
        let picked = pick_asset(&assets, false, "linux").unwrap();
        assert!(picked.name.contains("linux"));
    }
}
