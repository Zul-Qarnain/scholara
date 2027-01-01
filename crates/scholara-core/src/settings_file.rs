//! The device-local `settings.json`, shared by every shell.
//!
//! The desktop app owns the typed view of this file (theme, group, update
//! preferences); the CLI and the mobile shells need the same file for
//! theme operations without depending on the desktop crate. So the path
//! rule and the theme operations live here, in the headless core, and
//! they edit the JSON as a document: keys this module does not know
//! (group, updates, anything a newer shell adds) are preserved exactly.
//!
//! On-disk theme state:
//!
//! ```json
//! {
//!   "theme": "midnight",
//!   "custom_themes": [ { "name": "Example", "is_dark": true, "colors": { … } } ],
//!   "active_custom_theme": "Example"
//! }
//! ```
//!
//! `theme` keeps naming the last chosen built-in (the fallback), and
//! `active_custom_theme` — present only while a custom theme is active —
//! names the custom scheme in use. An older build reading this file
//! therefore still finds a valid built-in theme instead of failing to
//! parse its settings.

use std::path::{Path, PathBuf};

use scholara_models::{
    BUILTIN_THEME_IDS, BUILTIN_THEME_NAMES, CustomTheme, ThemeError, builtin_theme, builtin_themes,
    is_builtin_name,
};
use serde_json::{Map, Value};
use thiserror::Error;

/// Why a settings/theme operation was refused.
#[derive(Debug, Error)]
pub enum SettingsError {
    /// Reading or writing the file failed.
    #[error("settings file: {0}")]
    Io(#[from] std::io::Error),
    /// The file exists but is not a JSON object.
    #[error("settings file is not valid JSON: {0}")]
    Json(String),
    /// The theme itself is invalid.
    #[error("{0}")]
    Theme(#[from] ThemeError),
    /// No built-in or custom theme has that name.
    #[error("no theme named {0:?}")]
    UnknownTheme(String),
    /// Built-in themes cannot be deleted or overwritten.
    #[error("{0:?} is a built-in theme and cannot be deleted")]
    BuiltinTheme(String),
}

/// The settings file every shell on this device shares.
///
/// `$XDG_CONFIG_HOME/scholara/settings.json` when that variable is set
/// (honoured on every platform so tests can isolate the settings);
/// otherwise `%APPDATA%\scholara\settings.json` on Windows,
/// `~/Library/Application Support/scholara/settings.json` on macOS, and
/// `~/.config/scholara/settings.json` on Linux and the BSDs. This is the
/// exact rule the desktop app has always used — the CLI must not invent
/// a second location.
#[must_use]
pub fn settings_path() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
    {
        return xdg.join("scholara").join("settings.json");
    }
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(|home| PathBuf::from(home).join("AppData").join("Roaming"))
        })
        .unwrap_or_else(|| PathBuf::from("."));
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME")
        .map(|home| {
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
        })
        .unwrap_or_else(|| PathBuf::from("."));
    #[cfg(not(any(windows, target_os = "macos")))]
    let base = std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join(".config"))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("scholara").join("settings.json")
}

/// Where pre-alpha.6 desktop builds put the settings on every platform.
/// Read as a fallback (and adopted on the next save) so a CLI theme
/// change cannot orphan a macOS/Windows user's existing preferences.
fn legacy_settings_path() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|home| {
            PathBuf::from(home)
                .join(".config")
                .join("scholara")
                .join("settings.json")
        })
}

/// Read the settings document at `path`.
///
/// A missing file is an empty document, not an error — the defaults
/// apply. A file that exists but does not parse IS an error here (the
/// desktop app falls back to defaults when *starting*, but a CLI write
/// must never silently replace a file it could not read).
pub fn load_settings_value(path: &Path) -> Result<Value, SettingsError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // Adopt the legacy location's contents, like the desktop app.
            match legacy_settings_path()
                .filter(|legacy| legacy != path)
                .and_then(|legacy| std::fs::read_to_string(legacy).ok())
            {
                Some(text) => text,
                None => return Ok(Value::Object(Map::new())),
            }
        }
        Err(e) => return Err(SettingsError::Io(e)),
    };
    let value: Value =
        serde_json::from_str(&text).map_err(|e| SettingsError::Json(e.to_string()))?;
    if !value.is_object() {
        return Err(SettingsError::Json(
            "the top level is not a JSON object".into(),
        ));
    }
    Ok(value)
}

/// Write the settings document to `path`, creating parent directories.
///
/// The write is atomic from a reader's point of view: a temporary sibling
/// is written and synced, then renamed over the target, so a crash
/// mid-save leaves the old settings rather than half a file.
pub fn save_settings_value(path: &Path, value: &Value) -> Result<(), SettingsError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let text =
        serde_json::to_string_pretty(value).map_err(|e| SettingsError::Json(e.to_string()))?;
    let tmp = path.with_extension(format!("json.tmp-{}", std::process::id()));
    {
        use std::io::Write;
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.write_all(b"\n")?;
        file.sync_all()?;
    }
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(())
}

fn object_mut(value: &mut Value) -> &mut Map<String, Value> {
    value
        .as_object_mut()
        .expect("settings documents are objects (checked on load)")
}

/// The custom themes stored in a settings document.
///
/// Entries that do not parse as a theme are skipped here (one broken
/// entry must not hide the rest); the raw array is left untouched by
/// every operation in this module except replacing/removing the entry
/// it was asked about.
#[must_use]
pub fn custom_themes_in(value: &Value) -> Vec<CustomTheme> {
    value
        .get("custom_themes")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| serde_json::from_value::<CustomTheme>(entry.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// The display name of the theme a settings document currently selects:
/// the active custom theme when it still exists, else the built-in the
/// `theme` key names (Midnight when absent or unknown).
#[must_use]
pub fn active_theme_name(value: &Value) -> String {
    if let Some(active) = value.get("active_custom_theme").and_then(Value::as_str)
        && let Some(theme) = custom_themes_in(value)
            .into_iter()
            .find(|theme| theme.name.eq_ignore_ascii_case(active.trim()))
    {
        return theme.name;
    }
    let id = value
        .get("theme")
        .and_then(Value::as_str)
        .unwrap_or("midnight");
    builtin_theme(id).map_or_else(|| "Midnight".to_owned(), |theme| theme.name)
}

/// One row of `theme list`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ThemeListEntry {
    /// Display name.
    pub name: String,
    /// Whether the scheme is dark.
    pub is_dark: bool,
    /// True for Midnight / Parchment / Ink.
    pub builtin: bool,
    /// True for the scheme currently in use.
    pub active: bool,
}

/// Every theme the user can pick: built-ins first (picker order), then
/// custom themes in stored order.
pub fn list_themes(path: &Path) -> Result<Vec<ThemeListEntry>, SettingsError> {
    let value = load_settings_value(path)?;
    let active = active_theme_name(&value);
    let mut entries: Vec<ThemeListEntry> = builtin_themes()
        .into_iter()
        .map(|theme| ThemeListEntry {
            active: theme.name == active,
            name: theme.name,
            is_dark: theme.is_dark,
            builtin: true,
        })
        .collect();
    for theme in custom_themes_in(&value) {
        entries.push(ThemeListEntry {
            active: theme.name == active,
            name: theme.name,
            is_dark: theme.is_dark,
            builtin: false,
        });
    }
    Ok(entries)
}

/// Make sure the document names a built-in fallback scheme. A settings
/// file first created by a theme command otherwise has custom themes
/// and no `theme` key, which older builds (and any reader that
/// requires the key) cannot use as the fallback.
fn ensure_theme_fallback(object: &mut serde_json::Map<String, Value>) {
    object
        .entry("theme".to_owned())
        .or_insert_with(|| Value::String(BUILTIN_THEME_IDS[0].to_owned()));
}

/// Pick a theme by name (built-in display name or id, or a custom name;
/// any case) and persist the choice. Returns the applied display name.
pub fn apply_theme(path: &Path, name: &str) -> Result<String, SettingsError> {
    let mut value = load_settings_value(path)?;
    if let Some(builtin) = builtin_theme(name) {
        let id = BUILTIN_THEME_IDS
            .iter()
            .zip(BUILTIN_THEME_NAMES.iter())
            .find(|(_, label)| label.eq_ignore_ascii_case(&builtin.name))
            .map(|(id, _)| *id)
            .expect("builtin has an id");
        let object = object_mut(&mut value);
        object.insert("theme".into(), Value::String(id.to_owned()));
        object.remove("active_custom_theme");
        save_settings_value(path, &value)?;
        return Ok(builtin.name);
    }
    let custom = custom_themes_in(&value)
        .into_iter()
        .find(|theme| theme.name.eq_ignore_ascii_case(name.trim()))
        .ok_or_else(|| SettingsError::UnknownTheme(name.trim().to_owned()))?;
    custom.validate_custom()?;
    ensure_theme_fallback(object_mut(&mut value));
    object_mut(&mut value).insert(
        "active_custom_theme".into(),
        Value::String(custom.name.clone()),
    );
    save_settings_value(path, &value)?;
    Ok(custom.name)
}

/// Add or replace a custom theme (matched by name, any case), optionally
/// making it the active scheme. The stored copy is normalized.
pub fn upsert_custom_theme(
    path: &Path,
    theme: &CustomTheme,
    make_active: bool,
) -> Result<CustomTheme, SettingsError> {
    theme.validate_custom()?;
    let theme = theme.normalized();
    let mut value = load_settings_value(path)?;
    let object = object_mut(&mut value);
    ensure_theme_fallback(object);
    let entries = object
        .entry("custom_themes")
        .or_insert_with(|| Value::Array(Vec::new()));
    let Some(entries) = entries.as_array_mut() else {
        return Err(SettingsError::Json(
            "\"custom_themes\" is not an array".into(),
        ));
    };
    let encoded = serde_json::to_value(&theme).map_err(|e| SettingsError::Json(e.to_string()))?;
    match entries.iter_mut().find(|entry| {
        entry
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|existing| existing.eq_ignore_ascii_case(&theme.name))
    }) {
        Some(slot) => *slot = encoded,
        None => entries.push(encoded),
    }
    if make_active {
        object.insert(
            "active_custom_theme".into(),
            Value::String(theme.name.clone()),
        );
    }
    save_settings_value(path, &value)?;
    Ok(theme)
}

/// Import a custom theme without changing which scheme is active.
pub fn import_custom_theme(path: &Path, theme: &CustomTheme) -> Result<CustomTheme, SettingsError> {
    upsert_custom_theme(path, theme, false)
}

/// The theme `name` refers to, built-in or custom — the export source.
pub fn find_theme(path: &Path, name: &str) -> Result<CustomTheme, SettingsError> {
    if let Some(builtin) = builtin_theme(name) {
        return Ok(builtin);
    }
    let value = load_settings_value(path)?;
    custom_themes_in(&value)
        .into_iter()
        .find(|theme| theme.name.eq_ignore_ascii_case(name.trim()))
        .ok_or_else(|| SettingsError::UnknownTheme(name.trim().to_owned()))
}

/// Delete a custom theme. Deleting the active one falls back to the
/// built-in named by `theme`. Built-ins are refused.
pub fn delete_custom_theme(path: &Path, name: &str) -> Result<String, SettingsError> {
    if is_builtin_name(name) {
        return Err(SettingsError::BuiltinTheme(name.trim().to_owned()));
    }
    let mut value = load_settings_value(path)?;
    let object = object_mut(&mut value);
    let Some(entries) = object
        .get_mut("custom_themes")
        .and_then(Value::as_array_mut)
    else {
        return Err(SettingsError::UnknownTheme(name.trim().to_owned()));
    };
    let before = entries.len();
    let mut removed_name = None;
    entries.retain(|entry| {
        let matches = entry
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|existing| existing.eq_ignore_ascii_case(name.trim()));
        if matches {
            removed_name = entry.get("name").and_then(Value::as_str).map(str::to_owned);
        }
        !matches
    });
    if entries.len() == before {
        return Err(SettingsError::UnknownTheme(name.trim().to_owned()));
    }
    let removed = removed_name.unwrap_or_else(|| name.trim().to_owned());
    if object
        .get("active_custom_theme")
        .and_then(Value::as_str)
        .is_some_and(|active| active.eq_ignore_ascii_case(&removed))
    {
        object.remove("active_custom_theme");
    }
    save_settings_value(path, &value)?;
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_settings() -> (PathBuf, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("scholara-settings-test-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("settings.json");
        (dir, path)
    }

    fn example(name: &str) -> CustomTheme {
        let mut theme = builtin_theme("Ink").expect("builtin");
        theme.name = name.into();
        theme.colors.accent = "#ff8800".into();
        theme
    }

    #[test]
    fn importing_into_a_missing_file_writes_a_builtin_fallback() {
        // A fresh machine: the first settings file comes from
        // `scholara theme import`. It must still name a built-in
        // fallback scheme for readers that require the `theme` key.
        let (_dir, path) = temp_settings();
        import_custom_theme(&path, &example("Sunset")).expect("import");
        apply_theme(&path, "Sunset").expect("apply");
        let value = load_settings_value(&path).expect("read back");
        assert_eq!(value["theme"], "midnight");
        assert_eq!(value["active_custom_theme"], "Sunset");
    }

    #[test]
    fn theme_operations_round_trip_and_preserve_other_keys() {
        let (dir, path) = temp_settings();
        std::fs::write(
            &path,
            r#"{"theme":"parchment","group":{"transport":"git","path":"/tmp/group"},"updates":{"check":false}}"#,
        )
        .expect("seed settings");

        // Import (normalized), list, apply, export, delete.
        let imported = import_custom_theme(&path, &example("Sunset")).expect("import");
        assert_eq!(imported.colors.accent, "#FF8800", "colours normalize");

        let listed = list_themes(&path).expect("list");
        assert_eq!(listed.len(), 4);
        assert!(listed[1].active, "Parchment is still active: {listed:?}");
        assert_eq!(listed[3].name, "Sunset");
        assert!(!listed[3].builtin && !listed[3].active);

        assert_eq!(apply_theme(&path, "sunset").expect("apply"), "Sunset");
        let listed = list_themes(&path).expect("list after apply");
        assert!(listed[3].active && !listed[1].active);

        let exported = find_theme(&path, "Sunset").expect("export source");
        assert_eq!(exported, imported);
        // Built-ins export in the same format.
        assert_eq!(find_theme(&path, "ink").expect("builtin").name, "Ink");

        // Applying a built-in clears the custom selection.
        assert_eq!(apply_theme(&path, "Midnight").expect("apply"), "Midnight");
        let value = load_settings_value(&path).expect("reload");
        assert_eq!(value["theme"], "midnight");
        assert!(value.get("active_custom_theme").is_none());
        // Keys this module does not own survive every write.
        assert_eq!(value["group"]["path"], "/tmp/group");
        assert_eq!(value["updates"]["check"], false);

        // Deleting the active custom theme falls back to the built-in.
        apply_theme(&path, "Sunset").expect("re-apply");
        assert_eq!(
            delete_custom_theme(&path, "SUNSET").expect("delete"),
            "Sunset"
        );
        let listed = list_themes(&path).expect("list after delete");
        assert_eq!(listed.len(), 3);
        assert!(listed[0].active, "Midnight fallback: {listed:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn theme_operations_refuse_builtins_and_unknown_names() {
        let (dir, path) = temp_settings();
        assert!(matches!(
            delete_custom_theme(&path, "Midnight"),
            Err(SettingsError::BuiltinTheme(_))
        ));
        assert!(matches!(
            apply_theme(&path, "Nope"),
            Err(SettingsError::UnknownTheme(_))
        ));
        assert!(matches!(
            import_custom_theme(&path, &example("Parchment")),
            Err(SettingsError::Theme(ThemeError::ReservedName(_)))
        ));
        let mut broken = example("Broken");
        broken.colors.text = "red".into();
        assert!(matches!(
            import_custom_theme(&path, &broken),
            Err(SettingsError::Theme(ThemeError::InvalidColor { .. }))
        ));
        // Nothing was written by the refused operations.
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_file_lists_builtins_with_midnight_active() {
        let (dir, path) = temp_settings();
        let listed = list_themes(&path).expect("list");
        assert_eq!(listed.len(), 3);
        assert!(listed[0].active && listed[0].name == "Midnight");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_settings_file_is_an_error_not_a_replacement() {
        let (dir, path) = temp_settings();
        std::fs::write(&path, "{ not json").expect("seed");
        assert!(matches!(
            apply_theme(&path, "Ink"),
            Err(SettingsError::Json(_))
        ));
        assert_eq!(
            std::fs::read_to_string(&path).expect("still there"),
            "{ not json",
            "the unreadable file must not be overwritten"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
