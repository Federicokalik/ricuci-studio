// SPDX-License-Identifier: AGPL-3.0-or-later

//! The user's settings (ADR 0025, points 4–5): interface level, theme,
//! panels, accent colour, automatic save, the folders of the Library, the
//! defaults of the editor, and whether the first start is done.
//!
//! Module rules:
//! - kept in `settings.json` in the data folder (desktop) or in
//!   `localStorage` under `ricuci.settings` (browser) through
//!   [`crate::stored`]; loaded on first use;
//! - the saved text is untrusted: every field is read on its own, a value out
//!   of its domain is the default, fields this version does not know are kept
//!   and written back; a text that does not read is set aside, never
//!   overwritten;
//! - units are mm and the language is Italian only (P11 brings the others).

use serde_json::{Map, Value};

use crate::editor::{Mode, PanelStyle};
use crate::stored::{Content, Names, Place};

/// Largest saved text, bytes.
pub const MAX_SETTINGS_BYTES: usize = 64 * 1024;
/// Most folders of the Library.
pub const MAX_LIBRARY_FOLDERS: usize = 32;
/// Longest folder or file path, bytes.
pub const MAX_FOLDER_BYTES: usize = 4096;
/// Most recent files (desktop).
pub const MAX_RECENT: usize = 12;
/// Version of the saved form.
const VERSION: u64 = 1;

const NAMES: Names = Names {
    file: "settings.json",
    key: "ricuci.settings",
    max_bytes: MAX_SETTINGS_BYTES,
};

/// The accent colours offered (mockup `PrimoAvvio`, `Impostazioni`): the
/// first is the one of Ricuci.
pub const ACCENTS: [u32; 5] = [
    0x00E5_482D,
    0x002F_6FDB,
    0x002E_9E6B,
    0x007A_4FD6,
    0x00C9_8A12,
];

/// Which theme the interface uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeChoice {
    /// The one of the system.
    #[default]
    System,
    /// Light.
    Light,
    /// Dark.
    Dark,
}

/// Defaults of the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditorDefaults {
    /// The grid under the design.
    pub show_grid: bool,
    /// The numbers of the stitch check on the hoop.
    pub show_issues: bool,
    /// Automatic holes in the new designs.
    pub auto_holes: bool,
    /// Automatic merges in the new designs.
    pub auto_merge: bool,
}

impl Default for EditorDefaults {
    fn default() -> Self {
        Self {
            show_grid: true,
            show_issues: true,
            auto_holes: true,
            auto_merge: true,
        }
    }
}

/// The settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The first start was completed or skipped.
    pub first_start_done: bool,
    /// Simple or Expert.
    pub mode: Mode,
    /// Theme.
    pub theme: ThemeChoice,
    /// Where the panels sit.
    pub panels: PanelStyle,
    /// Accent colour, `0xRRGGBB`, one of [`ACCENTS`].
    pub accent: u32,
    /// A version every 2 minutes when the design changed (ADR 0028).
    pub autosave: bool,
    /// Folders the Library reads (desktop).
    pub library_folders: Vec<String>,
    /// Files opened or saved last, newest first (desktop paths).
    pub recent_files: Vec<String>,
    /// Defaults of the editor.
    pub editor: EditorDefaults,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            first_start_done: false,
            mode: Mode::Simple,
            theme: ThemeChoice::System,
            panels: PanelStyle::Docked,
            accent: ACCENTS[0],
            autosave: true,
            library_folders: Vec::new(),
            recent_files: Vec::new(),
            editor: EditorDefaults::default(),
        }
    }
}

/// Why the settings could not be saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsError {
    /// A field is out of its range: which one.
    Invalid(&'static str),
    /// The disk or the browser refused the write.
    Write,
}

/// The settings and where they are kept.
#[derive(Debug, Default)]
pub struct SettingsStore {
    settings: Settings,
    /// Fields of the saved text this version does not know.
    extra: Map<String, Value>,
    place: Place,
    loaded: bool,
    /// The saved text does not read and could not be set aside: a save would
    /// lose it.
    unreadable: bool,
}

impl SettingsStore {
    /// Settings in memory only (interface tests).
    #[must_use]
    pub fn session(settings: Settings) -> Self {
        Self {
            settings,
            extra: Map::new(),
            place: Place::Session,
            loaded: true,
            unreadable: false,
        }
    }

    /// A store in the data folder `folder`.
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn in_folder(folder: &std::path::Path) -> Self {
        Self {
            place: Place::in_folder(folder),
            ..Self::default()
        }
    }

    /// Loads the saved settings on first use.
    pub fn ensure_loaded(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        self.place.resolve();
        match self.place.read(NAMES) {
            Content::Nothing => {}
            Content::Text(text) => match parse(&text) {
                Some((settings, extra)) => {
                    self.settings = settings;
                    self.extra = extra;
                }
                None => self.unreadable = !self.place.set_aside(NAMES),
            },
            Content::Unreadable => self.unreadable = !self.place.set_aside(NAMES),
        }
    }

    /// The settings (loaded if needed).
    pub fn get(&mut self) -> &Settings {
        self.ensure_loaded();
        &self.settings
    }

    /// The settings as they are, without loading.
    #[must_use]
    pub fn current(&self) -> &Settings {
        &self.settings
    }

    /// Changes the settings with `change` and saves them. Nothing changes on
    /// error.
    ///
    /// # Errors
    ///
    /// [`SettingsError::Invalid`] for a value out of its range,
    /// [`SettingsError::Write`] when the place refuses the text.
    pub fn update(&mut self, change: impl FnOnce(&mut Settings)) -> Result<(), SettingsError> {
        self.ensure_loaded();
        let mut next = self.settings.clone();
        change(&mut next);
        validate(&next)?;
        if self.unreadable {
            if !self.place.set_aside(NAMES) {
                return Err(SettingsError::Write);
            }
            self.unreadable = false;
        }
        let text = to_json(&next, &self.extra);
        if text.len() > MAX_SETTINGS_BYTES {
            return Err(SettingsError::Invalid("library_folders"));
        }
        if !self.place.write(NAMES, &text) {
            return Err(SettingsError::Write);
        }
        self.settings = next;
        Ok(())
    }
}

/// Checks every field.
///
/// # Errors
///
/// The name of the first field out of its range.
pub fn validate(settings: &Settings) -> Result<(), SettingsError> {
    if !ACCENTS.contains(&settings.accent) {
        return Err(SettingsError::Invalid("accent"));
    }
    let folders_ok = settings.library_folders.len() <= MAX_LIBRARY_FOLDERS
        && settings.library_folders.iter().all(|f| path_ok(f));
    if !folders_ok {
        return Err(SettingsError::Invalid("library_folders"));
    }
    let recent_ok = settings.recent_files.len() <= MAX_RECENT
        && settings.recent_files.iter().all(|f| path_ok(f));
    if !recent_ok {
        return Err(SettingsError::Invalid("recent_files"));
    }
    Ok(())
}

fn path_ok(path: &str) -> bool {
    !path.trim().is_empty() && path.len() <= MAX_FOLDER_BYTES && !path.chars().any(char::is_control)
}

fn hex(rgb: u32) -> String {
    format!("#{rgb:06X}")
}

fn parse_hex(text: &str) -> Option<u32> {
    let digits = text.strip_prefix('#')?;
    (digits.len() == 6)
        .then(|| u32::from_str_radix(digits, 16).ok())
        .flatten()
}

/// The JSON of `settings`, with the unknown fields `extra` after the known
/// ones.
fn to_json(settings: &Settings, extra: &Map<String, Value>) -> String {
    let mut map = Map::new();
    map.insert("version".into(), VERSION.into());
    map.insert("first_start_done".into(), settings.first_start_done.into());
    map.insert(
        "mode".into(),
        match settings.mode {
            Mode::Simple => "simple",
            Mode::Expert => "expert",
        }
        .into(),
    );
    map.insert(
        "theme".into(),
        match settings.theme {
            ThemeChoice::System => "system",
            ThemeChoice::Light => "light",
            ThemeChoice::Dark => "dark",
        }
        .into(),
    );
    map.insert(
        "panels".into(),
        match settings.panels {
            PanelStyle::Docked => "docked",
            PanelStyle::Floating => "floating",
        }
        .into(),
    );
    map.insert("accent".into(), hex(settings.accent).into());
    map.insert("autosave".into(), settings.autosave.into());
    map.insert(
        "library_folders".into(),
        settings.library_folders.clone().into(),
    );
    map.insert("recent_files".into(), settings.recent_files.clone().into());
    let editor = &settings.editor;
    let mut e = Map::new();
    e.insert("show_grid".into(), editor.show_grid.into());
    e.insert("show_issues".into(), editor.show_issues.into());
    e.insert("auto_holes".into(), editor.auto_holes.into());
    e.insert("auto_merge".into(), editor.auto_merge.into());
    map.insert("editor".into(), Value::Object(e));
    for (key, value) in extra {
        if !map.contains_key(key) {
            map.insert(key.clone(), value.clone());
        }
    }
    serde_json::to_string_pretty(&Value::Object(map)).unwrap_or_default()
}

/// The settings of a saved text and its unknown fields; `None` when the text
/// is not a JSON object.
fn parse(text: &str) -> Option<(Settings, Map<String, Value>)> {
    let Value::Object(mut map) = serde_json::from_str::<Value>(text).ok()? else {
        return None;
    };
    let defaults = Settings::default();
    let flag = |map: &Map<String, Value>, key: &str, default: bool| {
        map.get(key).and_then(Value::as_bool).unwrap_or(default)
    };
    let word = |map: &Map<String, Value>, key: &str| {
        map.get(key).and_then(Value::as_str).map(str::to_owned)
    };
    let paths = |map: &Map<String, Value>, key: &str, most: usize| -> Vec<String> {
        map.get(key)
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .filter(|f| path_ok(f))
                    .take(most)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut settings = Settings {
        first_start_done: flag(&map, "first_start_done", defaults.first_start_done),
        mode: match word(&map, "mode").as_deref() {
            Some("expert") => Mode::Expert,
            _ => Mode::Simple,
        },
        theme: match word(&map, "theme").as_deref() {
            Some("light") => ThemeChoice::Light,
            Some("dark") => ThemeChoice::Dark,
            _ => ThemeChoice::System,
        },
        panels: match word(&map, "panels").as_deref() {
            Some("floating") => PanelStyle::Floating,
            _ => PanelStyle::Docked,
        },
        accent: word(&map, "accent")
            .as_deref()
            .and_then(parse_hex)
            .filter(|rgb| ACCENTS.contains(rgb))
            .unwrap_or(defaults.accent),
        autosave: flag(&map, "autosave", defaults.autosave),
        library_folders: paths(&map, "library_folders", MAX_LIBRARY_FOLDERS),
        recent_files: paths(&map, "recent_files", MAX_RECENT),
        editor: defaults.editor,
    };
    if let Some(Value::Object(e)) = map.get("editor") {
        let d = EditorDefaults::default();
        settings.editor = EditorDefaults {
            show_grid: flag(e, "show_grid", d.show_grid),
            show_issues: flag(e, "show_issues", d.show_issues),
            auto_holes: flag(e, "auto_holes", d.auto_holes),
            auto_merge: flag(e, "auto_merge", d.auto_merge),
        };
    }
    for known in [
        "version",
        "first_start_done",
        "mode",
        "theme",
        "panels",
        "accent",
        "autosave",
        "library_folders",
        "recent_files",
        "editor",
    ] {
        map.remove(known);
    }
    Some((settings, map))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn folder(tag: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ricuci-settings-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn settings_come_back_after_a_restart() {
        let dir = folder("restart");
        let mut store = SettingsStore::in_folder(&dir);
        assert_eq!(store.get(), &Settings::default());
        store
            .update(|s| {
                s.first_start_done = true;
                s.mode = Mode::Expert;
                s.theme = ThemeChoice::Dark;
                s.panels = PanelStyle::Floating;
                s.accent = ACCENTS[2];
                s.autosave = false;
                s.library_folders = vec![r"D:\Ricami".into()];
                s.recent_files = vec![r"D:\Ricami\rosa.ric".into()];
                s.editor.show_grid = false;
            })
            .unwrap();
        let saved = store.current().clone();
        let mut again = SettingsStore::in_folder(&dir);
        assert_eq!(again.get(), &saved);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bad_values_read_as_defaults_and_unknown_fields_stay() {
        let dir = folder("untrusted");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.json"),
            r##"{"mode":"expert","theme":42,"accent":"#123456","library_folders":["ok","",7],"futuro":{"x":[1,null]}}"##,
        )
        .unwrap();
        let mut store = SettingsStore::in_folder(&dir);
        let s = store.get().clone();
        assert_eq!(s.mode, Mode::Expert);
        assert_eq!(s.theme, ThemeChoice::System);
        assert_eq!(s.accent, ACCENTS[0]);
        assert_eq!(s.library_folders, vec!["ok".to_owned()]);
        store.update(|s| s.autosave = false).unwrap();
        let text = std::fs::read_to_string(dir.join("settings.json")).unwrap();
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["futuro"]["x"][0], 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_text_that_does_not_read_is_set_aside() {
        let dir = folder("broken");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.json"), b"[non un oggetto").unwrap();
        let mut store = SettingsStore::in_folder(&dir);
        assert_eq!(store.get(), &Settings::default());
        assert!(dir.join("settings.json.bad").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn out_of_range_values_are_refused() {
        let mut store = SettingsStore::session(Settings::default());
        assert_eq!(
            store.update(|s| s.accent = 0x0012_3456),
            Err(SettingsError::Invalid("accent"))
        );
        assert_eq!(
            store.update(|s| s.library_folders = vec!["a\nb".into()]),
            Err(SettingsError::Invalid("library_folders"))
        );
        assert_eq!(store.current(), &Settings::default());
    }
}
