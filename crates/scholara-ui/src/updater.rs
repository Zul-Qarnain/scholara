//! Desktop update state, on top of the shared checker.
//!
//! All the logic — version comparison (including `alpha.N`), asset
//! picking per OS/arch, the GitHub Releases fetch, verified downloads,
//! replace-with-backup — lives in `scholara_core::update`, shared with
//! the CLI so the two shells cannot drift. This module only adds the
//! state the shell renders and the AppImage relaunch.
//!
//! Rules the shell enforces (docs/UPDATES.md): automatic checks at
//! most once a day and only when the Settings toggle is on; a newer
//! release is a banner the user acts on ("Update now / Later / Turn
//! off auto-check"); nothing ever installs silently.

pub use scholara_core::update::{
    AssetInfo, InstallKind, Platform, ReleaseInfo, current_appimage, download_asset_blocking,
    downloads_dir, due_for_auto_check, fetch_newest_blocking, install_instructions,
    is_appimage_name, is_newer, now_unix, open_url, replace_with_backup, reveal_path, same_version,
};

/// What the shell is currently doing about updates.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum UpdateState {
    /// Nothing to show.
    #[default]
    Idle,
    /// A check is in flight.
    Checking,
    /// A newer release exists and awaits the user's word.
    Available(ReleaseInfo),
    /// The update download (and, for an AppImage, replace) is running.
    Downloading,
    /// Downloaded to this path; the user finishes the install by hand
    /// (Windows/macOS desktop packages cannot replace a running app).
    Downloaded(String),
    /// The new AppImage is on disk; a restart picks it up.
    Installed(String),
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
