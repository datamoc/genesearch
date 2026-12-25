//! Optional contextual enrichment scaffolding (S12).
//!
//! Strictly disabled by default (local-first). No network call is made unless
//! the user explicitly enables it. Every cached answer is stored locally in JSON
//! and a hard guard rejects any outbound query that would contain a person name.

#![allow(dead_code)]

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};

/// Three strictly separated weather evidence levels (S12.3): never mixed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WeatherKind {
    /// Measured daily station within ~50 km (Météo-France / GHCN-Daily).
    Station,
    /// ERA5 reanalysis via Open-Meteo (from 1940).
    Reanalysis,
    /// Reconstructed season anomaly (Luterbacher / Xoplaki, Europe 1500–2002).
    Season,
}

impl WeatherKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Station => "Relevé de station",
            Self::Reanalysis => "Réanalyse ERA5",
            Self::Season => "Saison reconstituée (anomalie)",
        }
    }
}

/// Confidence levels for linking an ancestor to a notable Wikidata entry (S12.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotableLinkLevel {
    Certain,
    Consistent,
    Likely,
    ToCheck,
}

/// Permanent local JSON cache for external enrichment responses (S12).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnrichmentCache {
    pub enabled: bool,
    pub entries: BTreeMap<String, String>,
    pub rejected_links: BTreeMap<String, String>,
}

impl EnrichmentCache {
    pub fn load(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        let Ok(value) = serde_json::from_str::<Value>(&raw) else {
            return Self::default();
        };
        let Some(obj) = value.as_object() else {
            return Self::default();
        };
        let enabled = obj.get("enabled").and_then(Value::as_bool).unwrap_or(false);
        let read_map = |key: &str| {
            obj.get(key)
                .and_then(Value::as_object)
                .map(|map| {
                    map.iter()
                        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                        .collect::<BTreeMap<_, _>>()
                })
                .unwrap_or_default()
        };
        Self {
            enabled,
            entries: read_map("entries"),
            rejected_links: read_map("rejected_links"),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .with_context(|| format!("Impossible de créer le dossier {}", parent.display()))?;
        }
        let mut entries = Map::new();
        for (k, v) in &self.entries {
            entries.insert(k.clone(), json!(v));
        }
        let mut rejected = Map::new();
        for (k, v) in &self.rejected_links {
            rejected.insert(k.clone(), json!(v));
        }
        let payload = json!({
            "enabled": self.enabled,
            "entries": Value::Object(entries),
            "rejected_links": Value::Object(rejected),
        });
        let text = serde_json::to_string_pretty(&payload)?;
        fs::write(path, text)
            .with_context(|| format!("Impossible d’écrire le cache {}", path.display()))
    }

    /// Reject a candidate notable link with a reason so it is not proposed again.
    pub fn reject_link(&mut self, key: impl Into<String>, reason: impl Into<String>) {
        self.rejected_links.insert(key.into(), reason.into());
    }

    pub fn is_rejected(&self, key: &str) -> bool {
        self.rejected_links.contains_key(key)
    }

    pub fn default_path(database_folder: &Path) -> PathBuf {
        database_folder.join("enrichissement_cache.json")
    }
}

/// Hard privacy guard (S12 / principle 8): refuse any outbound query containing
/// a known person name. Only place names, codes and bare dates may leave the machine.
pub fn ensure_no_person_name_in_query(
    query: &str,
    forbidden_names: &BTreeSet<String>,
) -> Result<()> {
    let lower = query.to_lowercase();
    for name in forbidden_names {
        let needle = name.trim().to_lowercase();
        if needle.len() >= 4 && lower.contains(&needle) {
            bail!("Requête externe bloquée par le garde-fou vie privée (nom de personne détecté).");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enrichment_cache_defaults_to_disabled_and_persists() {
        let dir = std::env::temp_dir().join(format!("arbre-gpui-enrich-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create dir");
        let path = EnrichmentCache::default_path(&dir);

        let mut cache = EnrichmentCache::load(&path);
        assert!(!cache.enabled);
        cache.entries.insert("insee:69123".into(), "Lyon".into());
        cache.reject_link("Q123:person:4", "date de naissance incompatible");
        cache.save(&path).expect("save cache");

        let reloaded = EnrichmentCache::load(&path);
        assert_eq!(
            reloaded.entries.get("insee:69123").map(String::as_str),
            Some("Lyon")
        );
        assert!(reloaded.is_rejected("Q123:person:4"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn outbound_query_guard_blocks_person_names() {
        let mut names = BTreeSet::new();
        names.insert("Jean Martin".to_string());
        assert!(ensure_no_person_name_in_query("citycode=69123&date=1840-05-12", &names).is_ok());
        assert!(ensure_no_person_name_in_query("q=Jean Martin Lyon", &names).is_err());
    }

    #[test]
    fn weather_levels_remain_distinct() {
        assert_ne!(
            WeatherKind::Station.label(),
            WeatherKind::Reanalysis.label()
        );
        assert_ne!(WeatherKind::Reanalysis.label(), WeatherKind::Season.label());
        let _ = NotableLinkLevel::Certain;
    }
}
