//! Persistent configuration (`arbre-gpui.json`), recent databases (MRU) and
//! startup database path resolution.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde_json::{Map, Value, json};

use crate::services;

pub const CONFIG_FILE_NAME: &str = "arbre-gpui.json";
pub const MAX_RECENT_DATABASES: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentDatabase {
    pub path: String,
    pub last_opened: String,
    pub pinned: bool,
}

impl RecentDatabase {
    pub fn file_name(&self) -> String {
        Path::new(&self.path)
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.path)
            .to_string()
    }

    pub fn folder(&self) -> String {
        Path::new(&self.path)
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(|parent| parent.display().to_string())
            .unwrap_or_else(|| ".".to_string())
    }

    fn to_json(&self) -> Value {
        json!({
            "path": self.path,
            "last_opened": self.last_opened,
            "pinned": self.pinned,
        })
    }

    fn from_json(value: &Value) -> Option<Self> {
        let obj = value.as_object()?;
        let path = obj.get("path")?.as_str()?.trim().to_string();
        if path.is_empty() {
            return None;
        }
        let last_opened = obj
            .get("last_opened")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let pinned = obj.get("pinned").and_then(Value::as_bool).unwrap_or(false);
        Some(Self {
            path,
            last_opened,
            pinned,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppConfig {
    pub last_database: Option<String>,
    pub recent_databases: Vec<RecentDatabase>,
    pub generations_by_view: BTreeMap<String, usize>,
}

impl AppConfig {
    /// Load configuration from the portable location (beside the executable),
    /// falling back to `%APPDATA%/arbre-gpui/arbre-gpui.json` (or XDG on Unix).
    ///
    /// Also returns a message when an unreadable file had to be set aside.
    pub fn load() -> (Self, Option<String>) {
        Self::load_first(&candidate_config_paths())
    }

    fn load_first(candidates: &[PathBuf]) -> (Self, Option<String>) {
        let mut warning = None;
        for candidate in candidates.iter().filter(|path| path.is_file()) {
            match Self::load_from(candidate) {
                Ok(config) => return (config, warning),
                Err(error) => {
                    // Kept under another name: saving must not erase it.
                    let kept = candidate.with_extension("illisible.json");
                    let _ = fs::rename(candidate, &kept);
                    warning = Some(format!(
                        "Réglages illisibles, repris à zéro. L’ancien fichier est gardé : {} ({error:#})",
                        kept.display()
                    ));
                }
            }
        }
        (Self::default(), warning)
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("Impossible de lire la configuration {}", path.display()))?;
        let value: Value = serde_json::from_str(&raw)
            .with_context(|| format!("Configuration JSON invalide : {}", path.display()))?;
        Ok(Self::from_json(&value))
    }

    /// Persist configuration atomically (temporary file + rename), preferring
    /// the portable path beside the executable and falling back to AppData.
    pub fn save(&self) -> Result<PathBuf> {
        let mut last_error = None;
        for candidate in candidate_config_paths() {
            match self.save_to(&candidate) {
                Ok(()) => return Ok(candidate),
                Err(error) => last_error = Some(error),
            }
        }
        Err(last_error.unwrap_or_else(|| {
            anyhow::anyhow!("Aucun emplacement disponible pour {CONFIG_FILE_NAME}")
        }))
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .with_context(|| format!("Impossible de créer le dossier {}", parent.display()))?;
        }
        let serialized = serde_json::to_string_pretty(&self.to_json())
            .context("Impossible de sérialiser la configuration")?;
        let temp_name = format!(
            ".{}.tmp",
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(CONFIG_FILE_NAME)
        );
        let temp_path = path.with_file_name(temp_name);
        fs::write(&temp_path, serialized).with_context(|| {
            format!(
                "Impossible d’écrire le fichier temporaire {}",
                temp_path.display()
            )
        })?;
        // `fs::rename` replaces an existing file, on Windows too.
        if let Err(error) = fs::rename(&temp_path, path) {
            let _ = fs::remove_file(&temp_path);
            return Err(error).with_context(|| {
                format!("Impossible de remplacer atomiquement {}", path.display())
            });
        }
        Ok(())
    }

    /// Record a database as opened, updating `last_database` and keeping the
    /// MRU list ordered (pinned entries first) and capped at `MAX_RECENT_DATABASES`.
    pub fn record_opened(&mut self, path: &Path) {
        self.record_opened_at(path, services::now_iso());
    }

    pub fn record_opened_at(&mut self, path: &Path, timestamp: String) {
        let normalized = normalize_path_string(path);
        self.last_database = Some(normalized.clone());
        let was_pinned = self
            .recent_databases
            .iter()
            .find(|entry| paths_equal(&entry.path, &normalized))
            .is_some_and(|entry| entry.pinned);
        self.recent_databases
            .retain(|entry| !paths_equal(&entry.path, &normalized));
        self.recent_databases.insert(
            0,
            RecentDatabase {
                path: normalized,
                last_opened: timestamp,
                pinned: was_pinned,
            },
        );
        self.sort_and_cap_recent();
    }

    /// Toggle whether a database stays pinned at the top of the MRU list.
    pub fn toggle_pin(&mut self, path: &str) {
        if let Some(entry) = self
            .recent_databases
            .iter_mut()
            .find(|entry| paths_equal(&entry.path, path))
        {
            entry.pinned = !entry.pinned;
        }
        self.sort_and_cap_recent();
    }

    fn sort_and_cap_recent(&mut self) {
        let mut pinned = Vec::new();
        let mut others = Vec::new();
        for entry in self.recent_databases.drain(..) {
            if entry.pinned {
                pinned.push(entry);
            } else {
                others.push(entry);
            }
        }
        pinned.extend(others);
        pinned.truncate(MAX_RECENT_DATABASES);
        self.recent_databases = pinned;
    }

    fn to_json(&self) -> Value {
        let mut generations = Map::new();
        for (view, count) in &self.generations_by_view {
            generations.insert(view.clone(), json!(count));
        }
        json!({
            "last_database": self.last_database,
            "recent_databases": self
                .recent_databases
                .iter()
                .map(RecentDatabase::to_json)
                .collect::<Vec<_>>(),
            "generations_par_vue": Value::Object(generations),
        })
    }

    fn from_json(value: &Value) -> Self {
        let Some(obj) = value.as_object() else {
            return Self::default();
        };
        let last_database = obj
            .get("last_database")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let mut recent_databases = obj
            .get("recent_databases")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(RecentDatabase::from_json)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        recent_databases.truncate(MAX_RECENT_DATABASES);
        let generations_by_view = obj
            .get("generations_par_vue")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .filter_map(|(k, v)| {
                        v.as_u64()
                            .and_then(|n| usize::try_from(n).ok())
                            .map(|n| (k.clone(), n))
                    })
                    .collect::<BTreeMap<_, _>>()
            })
            .unwrap_or_default();
        let mut config = Self {
            last_database,
            recent_databases,
            generations_by_view,
        };
        config.sort_and_cap_recent();
        config
    }
}

/// Resolution order (spec S1.3):
/// 1. Positional CLI argument `CHEMIN_DB`
/// 2. Environment variable `CHEMIN_DB`
/// 3. Last opened database in config (if the file still exists)
/// 4. `portable::find("arbre.db")`
/// 5. None -> show welcome screen (S1.5)
pub fn resolve_startup_database(
    cli_path: Option<PathBuf>,
    env_path: Option<PathBuf>,
    config: &AppConfig,
    portable_path: Option<PathBuf>,
) -> Option<PathBuf> {
    if cli_path.is_some() {
        return cli_path;
    }
    if let Some(path) = env_path
        && !path.as_os_str().is_empty()
    {
        return Some(path);
    }
    if let Some(last) = config.last_database.as_deref() {
        let candidate = PathBuf::from(last);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    portable_path
}

pub fn normalize_path_string(path: &Path) -> String {
    if let Ok(abs) = std::path::absolute(path) {
        return abs.display().to_string();
    }
    path.display().to_string()
}

fn paths_equal(left: &str, right: &str) -> bool {
    if cfg!(windows) {
        left.eq_ignore_ascii_case(right)
    } else {
        left == right
    }
}

fn candidate_config_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        paths.push(dir.join(CONFIG_FILE_NAME));
    }
    if let Some(appdata) = appdata_config_dir() {
        paths.push(appdata.join(CONFIG_FILE_NAME));
    }
    paths
}

fn appdata_config_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join("arbre-gpui"))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(|dir| PathBuf::from(dir).join("arbre-gpui"))
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(|home| PathBuf::from(home).join(".config").join("arbre-gpui"))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_resolution_follows_s1_3_priority_order() {
        let temp_dir =
            std::env::temp_dir().join(format!("arbre-gpui-config-resolve-{}", std::process::id()));
        let _ = fs::create_dir_all(&temp_dir);
        let existing_last = temp_dir.join("last.db");
        fs::write(&existing_last, b"db").expect("write temp file");

        let config = AppConfig {
            last_database: Some(existing_last.display().to_string()),
            ..Default::default()
        };

        let cli = PathBuf::from("cli.db");
        let env = PathBuf::from("env.db");
        let portable = PathBuf::from("portable.db");

        assert_eq!(
            resolve_startup_database(
                Some(cli.clone()),
                Some(env.clone()),
                &config,
                Some(portable.clone())
            ),
            Some(cli)
        );
        assert_eq!(
            resolve_startup_database(None, Some(env.clone()), &config, Some(portable.clone())),
            Some(env)
        );
        assert_eq!(
            resolve_startup_database(None, None, &config, Some(portable.clone())),
            Some(existing_last.clone())
        );

        let missing_config = AppConfig {
            last_database: Some(temp_dir.join("absent.db").display().to_string()),
            ..Default::default()
        };
        assert_eq!(
            resolve_startup_database(None, None, &missing_config, Some(portable.clone())),
            Some(portable)
        );
        assert_eq!(
            resolve_startup_database(None, None, &missing_config, None),
            None
        );

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn mru_is_capped_at_ten_and_keeps_pinned_first() {
        let mut config = AppConfig::default();
        for index in 0..12 {
            let path = PathBuf::from(format!("base_{index}.db"));
            config.record_opened_at(&path, format!("2026-12-25T10:{index:02}:00Z"));
            if index == 2 {
                let saved = config.recent_databases[0].path.clone();
                config.toggle_pin(&saved);
            }
        }
        assert_eq!(config.recent_databases.len(), MAX_RECENT_DATABASES);
        assert!(config.recent_databases[0].pinned);
        assert!(config.recent_databases[0].path.ends_with("base_2.db"));
        assert!(config.recent_databases[1].path.ends_with("base_11.db"));
    }

    #[test]
    fn unreadable_settings_are_set_aside() {
        let folder =
            std::env::temp_dir().join(format!("arbre-gpui-config-bad-{}", std::process::id()));
        fs::create_dir_all(&folder).expect("folder");
        let path = folder.join(CONFIG_FILE_NAME);
        fs::write(&path, "{ coupé").expect("write");
        let (config, warning) = AppConfig::load_first(std::slice::from_ref(&path));
        assert_eq!(config, AppConfig::default());
        assert!(warning.is_some());
        assert!(!path.exists());
        let kept = folder.join("arbre-gpui.illisible.json");
        assert_eq!(fs::read_to_string(kept).expect("kept"), "{ coupé");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn atomic_save_and_load_round_trip() {
        let temp_dir =
            std::env::temp_dir().join(format!("arbre-gpui-config-io-{}", std::process::id()));
        let _ = fs::create_dir_all(&temp_dir);
        let config_path = temp_dir.join(CONFIG_FILE_NAME);

        let mut config = AppConfig::default();
        let db_path = PathBuf::from("ma_base.db");
        config.record_opened_at(&db_path, "2026-12-25T16:00:00Z".into());
        config.generations_by_view.insert("eventail".into(), 7);
        config.save_to(&config_path).expect("save config");

        let loaded = AppConfig::load_from(&config_path).expect("load config");
        assert_eq!(loaded, config);
        assert!(!config_path.with_file_name(".arbre-gpui.json.tmp").exists());

        let _ = fs::remove_dir_all(&temp_dir);
    }
}
