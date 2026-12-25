//! Reapplicable corrections log (`edits.json`, spec S8.4 / `storigin/docs/DATA-MODEL.md`).
//!
//! Corrections live beside the database and are keyed by a stable person
//! fingerprint (`key`), so they survive renumbering across GEDCOM reimports.

#![allow(dead_code)]

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde_json::{Value, json};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use crate::model::{PersonId, Tree};

pub const EDITS_FILE_NAME: &str = "edits.json";

/// Stable fingerprint for matching a person across renumbered GEDCOM exports.
pub fn person_fingerprint(tree: &Tree, id: PersonId) -> Option<String> {
    let person = tree.person(id)?;
    let (birth, death) = tree.life_dates(id);
    let norm = |s: &str| {
        s.nfd()
            .filter(|c| !is_combining_mark(*c))
            .flat_map(char::to_lowercase)
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let name = norm(&person.full_name);
    let b = birth.as_deref().map(norm).unwrap_or_default();
    let d = death.as_deref().map(norm).unwrap_or_default();
    let parent_names = {
        let mut list: Vec<String> = tree
            .parents(id)
            .into_iter()
            .filter_map(|rel| tree.person(rel.person_id).map(|p| norm(&p.full_name)))
            .collect();
        list.sort();
        list.join("+")
    };
    Some(format!("{name}|{b}|{d}|{parent_names}"))
}

#[derive(Clone, Debug, PartialEq)]
pub enum EditOp {
    Place {
        label: String,
        name: String,
        lat: f64,
        lon: f64,
        country: Option<String>,
    },
    Person {
        key: String,
        field: String,
        value: String,
    },
    Story {
        title: String,
        years: Option<(i32, i32)>,
        text: String,
        places: Vec<String>,
    },
}

impl EditOp {
    fn to_json(&self) -> Value {
        match self {
            Self::Place {
                label,
                name,
                lat,
                lon,
                country,
            } => json!({
                "op": "place",
                "label": label,
                "name": name,
                "lat": lat,
                "lon": lon,
                "country": country,
            }),
            Self::Person { key, field, value } => json!({
                "op": "person",
                "key": key,
                "field": field,
                "value": value,
            }),
            Self::Story {
                title,
                years,
                text,
                places,
            } => json!({
                "op": "story",
                "title": title,
                "years": years.map(|(a, b)| json!([a, b])),
                "text": text,
                "places": places,
            }),
        }
    }

    fn from_json(value: &Value) -> Option<Self> {
        let obj = value.as_object()?;
        match obj.get("op")?.as_str()? {
            "place" => Some(Self::Place {
                label: obj.get("label")?.as_str()?.to_string(),
                name: obj.get("name")?.as_str()?.to_string(),
                lat: obj.get("lat")?.as_f64()?,
                lon: obj.get("lon")?.as_f64()?,
                country: obj
                    .get("country")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            }),
            "person" => Some(Self::Person {
                key: obj.get("key")?.as_str()?.to_string(),
                field: obj.get("field")?.as_str()?.to_string(),
                value: obj.get("value")?.as_str()?.to_string(),
            }),
            "story" => {
                let years = obj.get("years").and_then(Value::as_array).and_then(|arr| {
                    let a = arr.first()?.as_i64()? as i32;
                    let b = arr.get(1)?.as_i64()? as i32;
                    Some((a, b))
                });
                let places = obj
                    .get("places")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                Some(Self::Story {
                    title: obj.get("title")?.as_str()?.to_string(),
                    years,
                    text: obj.get("text")?.as_str()?.to_string(),
                    places,
                })
            }
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditsFile {
    pub ops: Vec<EditOp>,
}

impl EditsFile {
    pub fn default_path(database_folder: &Path) -> PathBuf {
        database_folder.join(EDITS_FILE_NAME)
    }

    pub fn load(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        let Ok(value) = serde_json::from_str::<Value>(&raw) else {
            return Self::default();
        };
        let ops = value
            .as_array()
            .map(|items| items.iter().filter_map(EditOp::from_json).collect())
            .unwrap_or_default();
        Self { ops }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .with_context(|| format!("Impossible de créer le dossier {}", parent.display()))?;
        }
        let payload = Value::Array(self.ops.iter().map(EditOp::to_json).collect());
        let serialized = serde_json::to_string_pretty(&payload)?;
        let temp = path.with_file_name(format!(".{EDITS_FILE_NAME}.tmp"));
        fs::write(&temp, serialized)
            .with_context(|| format!("Impossible d’écrire {}", temp.display()))?;
        #[cfg(windows)]
        if path.exists() {
            let _ = fs::remove_file(path);
        }
        if let Err(error) = fs::rename(&temp, path) {
            let _ = fs::remove_file(&temp);
            return Err(error)
                .with_context(|| format!("Impossible de remplacer {}", path.display()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_file_round_trips_atomically() {
        let dir = std::env::temp_dir().join(format!("arbre-gpui-edits-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create dir");
        let path = EditsFile::default_path(&dir);

        let edits = EditsFile {
            ops: vec![
                EditOp::Place {
                    label: "Le Moulin, Lisieux".into(),
                    name: "Lisieux".into(),
                    lat: 49.146,
                    lon: 0.226,
                    country: Some("FR".into()),
                },
                EditOp::Person {
                    key: "jean martin|1840|1910|".into(),
                    field: "occupation".into(),
                    value: "Boulanger".into(),
                },
            ],
        };
        edits.save(&path).expect("save edits");
        let loaded = EditsFile::load(&path);
        assert_eq!(loaded, edits);
        assert!(
            !path
                .with_file_name(format!(".{EDITS_FILE_NAME}.tmp"))
                .exists()
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
