//! The preferences that belong to the app, not to the library.
//!
//! The theme lives in a small JSON file under the user's configuration
//! directory — deliberately NOT in `library.sqlite`. The daemon is the only
//! writer of the library file (AGENTS.md §3.2), and a preference is not
//! library data: it must never travel to another device through the sync
//! log.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use scholara_models::CustomTheme;

use crate::theme::ThemeId;

/// The settings the app keeps for the user.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// The last chosen built-in scheme: the active one, unless
    /// `active_custom_theme` names a custom theme. Kept as the fallback
    /// so older builds still find a valid built-in in this file.
    /// Defaulted: a settings file first created by `scholara theme
    /// import` has custom themes and no built-in choice yet, and that
    /// must not make the whole file unreadable.
    #[serde(default)]
    pub theme: ThemeId,
    /// The user's own colour schemes (docs/THEMES.md).
    #[serde(default, deserialize_with = "de_custom_themes")]
    pub custom_themes: Vec<CustomTheme>,
    /// The custom theme in use, when one is. Absent = built-in active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_custom_theme: Option<String>,
    /// The group this library belongs to. Remembered on the device, never in
    /// the library: a preference is not library data.
    #[serde(default)]
    pub group: GroupSettings,
    /// Update-check preferences: also device-local, never synced.
    #[serde(default)]
    pub updates: UpdateSettings,
}

/// Custom themes, tolerantly: an entry that does not parse (hand-edited
/// file, a theme from a newer build) is skipped instead of taking the
/// whole settings file down with it.
fn de_custom_themes<'de, D>(deserializer: D) -> Result<Vec<CustomTheme>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let entries = Vec::<serde_json::Value>::deserialize(deserializer)?;
    Ok(entries
        .into_iter()
        .filter_map(|entry| serde_json::from_value(entry).ok())
        .collect())
}

impl Settings {
    /// The custom theme in use, when one is selected and still exists
    /// and valid.
    pub fn active_custom(&self) -> Option<&CustomTheme> {
        let active = self.active_custom_theme.as_deref()?;
        self.custom_themes
            .iter()
            .find(|theme| theme.name.eq_ignore_ascii_case(active.trim()))
            .filter(|theme| theme.validate_custom().is_ok())
    }

    /// The scheme to paint with: the active custom theme, else the
    /// built-in, in the shared theme format either way.
    pub fn resolved_theme(&self) -> CustomTheme {
        match self.active_custom() {
            Some(theme) => theme.clone(),
            None => self.theme.custom_theme(),
        }
    }
}

/// Whether the app checks for a newer release.
///
/// Checking is on by default — it is the only network call the app makes
/// unprompted, at most one GET to GitHub's releases API per day — and
/// the toggle in Settings turns it off. Installing is never silent:
/// a newer release shows a banner ("Update now / Later / Turn off
/// auto-check") and only the user's click downloads anything. The
/// shared logic lives in `scholara_core::update`; this struct is the
/// desktop's typed view of the same `updates` object the CLI reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateSettings {
    /// Periodically check for a newer release (at most once a day).
    #[serde(default = "default_true")]
    pub check: bool,
    /// Legacy field from builds that offered silent AppImage installs.
    /// Kept so old settings files round-trip; never acted on.
    #[serde(default)]
    pub auto_install: bool,
    /// The newest version the user dismissed ("Later"); not offered
    /// again until a different one appears. Empty means nothing dismissed.
    #[serde(default)]
    pub dismissed_version: String,
    /// Unix seconds of the last update check (manual or automatic);
    /// automatic checks run at most once a day. 0 = never checked.
    /// Absent in older settings files, hence defaulted.
    #[serde(default)]
    pub last_check_unix: i64,
}

impl Default for UpdateSettings {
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

/// Where the group's operation log lives.
///
/// Several people can work on the same papers. Everyone points their copy at
/// the same place, and the operations are merged there — last writer wins.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupSettings {
    /// Which transport the group uses.
    #[serde(default)]
    pub transport: SyncTransport,
    /// The op-log file, the shared folder, or the local clone of the repo.
    #[serde(default)]
    pub path: String,
    /// The group's Git remote.
    #[serde(default)]
    pub remote: String,
    /// The group's Git branch.
    #[serde(default)]
    pub branch: String,
    /// The WebDAV username. The password is deliberately NOT here:
    /// settings are plain JSON on disk, and there is no OS-keyring
    /// integration yet, so the password lives only in the sync
    /// dialog for the session (or in the
    /// `SCHOLARA_WEBDAV_PASSWORD` environment variable).
    #[serde(default)]
    pub username: String,
}

/// Where the operation log travels when a group syncs.
///
/// A group library is a shared place the members of a group meet: a file
/// handed over by hand, a shared folder (a cloud drive, a sync folder, a
/// network mount), a Git repository or a WebDAV collection — the group works on a repo together,
/// so the op log lives in the repo as ordinary files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncTransport {
    /// One JSONL file, handed over by hand.
    #[default]
    File,
    /// A shared folder every member can see.
    Folder,
    /// A Git repository: a local clone and the group's remote.
    Git,
    /// A WebDAV server: the group's collection URL plus a username;
    /// the password is session-only (see `GroupSettings::username`).
    #[serde(rename = "webdav")]
    WebDav,
}

impl SyncTransport {
    /// The name of the transport, as the daemon knows it.
    pub fn id(self) -> &'static str {
        match self {
            SyncTransport::File => "file",
            SyncTransport::Folder => "folder",
            SyncTransport::Git => "git",
            SyncTransport::WebDav => "webdav",
        }
    }

    /// The label on the button.
    pub fn label(self) -> &'static str {
        match self {
            SyncTransport::File => "Peer file",
            SyncTransport::Folder => "Shared folder",
            SyncTransport::Git => "Git repository",
            SyncTransport::WebDav => "WebDAV",
        }
    }

    /// What this transport needs, in one sentence.
    pub fn hint(self) -> &'static str {
        match self {
            SyncTransport::File => {
                "Exchange the operation log with a peer file: one JSONL file, handed over by hand."
            }
            SyncTransport::Folder => {
                "Point every member at the same folder — a cloud drive, a sync folder or a network mount. Each member writes its own batch files, so nobody overwrites anybody."
            }
            SyncTransport::Git => {
                "The group works on a repository together: the operation log lives in the repo as ordinary files, so the group gets the history and the review for free. Point the app at the clone and at the group's remote."
            }
            SyncTransport::WebDav => {
                "Point every member at the same WebDAV collection (Nextcloud, mod_dav, a hosted DAV folder) over https. The username is remembered on this device; the password is kept only for this session, never written to settings."
            }
        }
    }
}

/// The file the settings live in.
///
/// The path rule lives in `scholara-core::settings_file`, shared with
/// the CLI: `$XDG_CONFIG_HOME/scholara/settings.json` when that
/// variable is set (honoured on every platform so tests can isolate
/// the settings); otherwise `%APPDATA%\scholara\settings.json` on
/// Windows, `~/Library/Application Support/scholara/settings.json` on
/// macOS, and `~/.config/scholara/settings.json` on Linux and the BSDs.
pub fn config_path() -> PathBuf {
    scholara_core::settings_file::settings_path()
}

/// Where pre-alpha.6 builds put the settings on every platform:
/// `~/.config/scholara/settings.json`. Kept so `load` can adopt an
/// existing file when the platform path above first appears (macOS/
/// Windows), instead of silently orphaning the user's preferences.
fn legacy_config_path() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|home| {
            PathBuf::from(home)
                .join(".config")
                .join("scholara")
                .join("settings.json")
        })
}

/// Read the settings.
///
/// A missing or unreadable file is not an error: the app simply starts with
/// the defaults. Preferences are never worth refusing to start over.
///
/// When the platform-default file does not exist yet but a pre-alpha.6
/// `~/.config/…` file does, that file is adopted (copied over once) so
/// macOS/Windows users keep their settings across the move.
pub fn load() -> Settings {
    let path = config_path();
    let text = std::fs::read_to_string(&path).ok().or_else(|| {
        let legacy = legacy_config_path()?;
        let text = std::fs::read_to_string(&legacy).ok()?;
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&path, &text);
        Some(text)
    });
    let Some(text) = text else {
        return Settings::default();
    };
    match serde_json::from_str::<Settings>(&text) {
        Ok(settings) => settings,
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "settings file is unreadable");
            Settings::default()
        }
    }
}

/// Write the settings back to disk.
///
/// The typed fields are merged into the existing JSON document, so keys
/// this build does not know (written by the CLI or a newer shell) are
/// preserved exactly instead of being dropped on the next save.
pub fn save(settings: &Settings) -> Result<(), String> {
    let path = config_path();
    let mut document = scholara_core::settings_file::load_settings_value(&path)
        .unwrap_or_else(|_| serde_json::Value::Object(Default::default()));
    let typed = serde_json::to_value(settings).map_err(|e| e.to_string())?;
    if let (Some(document), Some(typed)) = (document.as_object_mut(), typed.as_object()) {
        for (key, value) in typed {
            document.insert(key.clone(), value.clone());
        }
        if settings.active_custom_theme.is_none() {
            document.remove("active_custom_theme");
        }
    }
    scholara_core::settings_file::save_settings_value(&path, &document).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_settings_use_the_default_scheme() {
        assert_eq!(Settings::default().theme, ThemeId::default());
    }

    #[test]
    fn settings_round_trip_through_json() {
        let settings = Settings {
            theme: ThemeId::Parchment,
            group: GroupSettings {
                transport: SyncTransport::Git,
                path: "/home/me/papers-group".into(),
                remote: "git@github.com:our-lab/papers.git".into(),
                branch: "main".into(),
                username: String::new(),
            },
            updates: UpdateSettings {
                check: true,
                auto_install: true,
                dismissed_version: "v0.1.0".into(),
                last_check_unix: 1_700_000_000,
            },
            ..Default::default()
        };
        let text = serde_json::to_string(&settings).expect("settings serialise");
        let back: Settings = serde_json::from_str(&text).expect("settings parse");
        assert_eq!(settings, back);
    }

    #[test]
    fn webdav_settings_never_carry_a_password() {
        let settings = Settings {
            group: GroupSettings {
                transport: SyncTransport::WebDav,
                path: "https://dav.example.com/group".into(),
                username: "reader".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let text = serde_json::to_string(&settings).expect("settings serialise");
        assert!(text.contains("webdav"), "got: {text}");
        assert!(text.contains("reader"), "got: {text}");
        assert!(!text.contains("password"), "got: {text}");
        let back: Settings = serde_json::from_str(&text).expect("settings parse");
        assert_eq!(settings, back);
    }

    #[test]
    fn an_old_settings_file_still_loads() {
        // A file written before the group existed has no `group` key.
        let settings: Settings =
            serde_json::from_str(r#"{"theme":"parchment"}"#).expect("the old file parses");
        assert_eq!(settings.theme, ThemeId::Parchment);
        assert_eq!(settings.group, GroupSettings::default());
        // …and no `updates` key either: checks on by default.
        assert_eq!(settings.updates, UpdateSettings::default());
        assert!(settings.updates.check);
        assert_eq!(settings.updates.last_check_unix, 0);
        // An old `updates` object without `last_check_unix` also loads.
        let old_updates: Settings = serde_json::from_str(
            r#"{"theme":"ink","updates":{"check":false,"dismissed_version":"v0.1.0-alpha.9"}}"#,
        )
        .expect("old updates object parses");
        assert!(!old_updates.updates.check);
        assert_eq!(old_updates.updates.dismissed_version, "v0.1.0-alpha.9");
        assert_eq!(old_updates.updates.last_check_unix, 0);
    }

    #[test]
    fn custom_themes_round_trip_and_resolve() {
        let mut custom = ThemeId::Ink.custom_theme();
        custom.name = "Example".into();
        let settings = Settings {
            theme: ThemeId::Midnight,
            custom_themes: vec![custom.clone()],
            active_custom_theme: Some("Example".into()),
            ..Default::default()
        };
        let text = serde_json::to_string(&settings).expect("serialise");
        assert!(text.contains(r#""custom_themes""#), "got: {text}");
        assert!(
            text.contains(r#""active_custom_theme":"Example""#),
            "got: {text}"
        );
        let back: Settings = serde_json::from_str(&text).expect("parse");
        assert_eq!(settings, back);
        assert_eq!(back.resolved_theme().name, "Example");
        // A dangling active name falls back to the built-in.
        let dangling = Settings {
            active_custom_theme: Some("Gone".into()),
            ..back.clone()
        };
        assert_eq!(dangling.resolved_theme().name, "Midnight");
        // One broken entry does not take the file down.
        let tolerant: Settings =
            serde_json::from_str(r#"{"theme":"ink","custom_themes":[{"bogus":true}]}"#)
                .expect("tolerant parse");
        assert_eq!(tolerant.theme, ThemeId::Ink);
        assert!(tolerant.custom_themes.is_empty());
    }

    #[test]
    fn a_cli_created_settings_file_without_a_builtin_still_loads() {
        // `scholara theme import` + `apply` on a fresh machine writes
        // custom_themes + active_custom_theme and no `theme` key. The
        // desktop must read that, not fall back to defaults (which the
        // startup save would then write over the custom themes).
        let custom = scholara_models::builtin_theme("Midnight").expect("builtin");
        let mut custom = custom;
        custom.name = "Smoke Violet".into();
        let text = serde_json::json!({
            "custom_themes": [custom],
            "active_custom_theme": "Smoke Violet",
        })
        .to_string();
        let settings: Settings = serde_json::from_str(&text).expect("cli file parses");
        assert_eq!(settings.theme, ThemeId::default());
        assert_eq!(
            settings.active_custom().map(|theme| theme.name.as_str()),
            Some("Smoke Violet")
        );
    }

    #[test]
    fn a_broken_file_falls_back_to_the_defaults() {
        assert_eq!(
            serde_json::from_str::<Settings>("{ not json").unwrap_or_default(),
            Settings::default()
        );
    }
}
