//! The preferences that belong to the app, not to the library.
//!
//! The theme lives in a small JSON file under the user's configuration
//! directory — deliberately NOT in `library.sqlite`. The daemon is the only
//! writer of the library file (AGENTS.md §3.2), and a preference is not
//! library data: it must never travel to another device through the sync
//! log.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::theme::ThemeId;

/// The settings the app keeps for the user.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// The active colour scheme.
    pub theme: ThemeId,
}

/// The file the settings live in.
///
/// `$XDG_CONFIG_HOME/scholara/settings.json`, falling back to
/// `~/.config/scholara/settings.json`.
pub fn config_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."));
            home.join(".config")
        });
    base.join("scholara").join("settings.json")
}

/// Read the settings.
///
/// A missing or unreadable file is not an error: the app simply starts with
/// the defaults. Preferences are never worth refusing to start over.
pub fn load() -> Settings {
    let path = config_path();
    let Ok(text) = std::fs::read_to_string(&path) else {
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
pub fn save(settings: &Settings) -> Result<(), String> {
    let path = config_path();
    if let Some(parent) = path.parent()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        return Err(format!("could not create {}: {e}", parent.display()));
    }
    let text = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("could not write {}: {e}", path.display()))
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
        };
        let text = serde_json::to_string(&settings).expect("settings serialise");
        let back: Settings = serde_json::from_str(&text).expect("settings parse");
        assert_eq!(settings, back);
    }

    #[test]
    fn a_broken_file_falls_back_to_the_defaults() {
        assert_eq!(
            serde_json::from_str::<Settings>("{ not json").unwrap_or_default(),
            Settings::default()
        );
    }
}
