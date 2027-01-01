//! GEDCOM 5.5.1 (UTF-8) import and export matching the Python reference
//! (`recherche-genealogique/scripts/gedcom_export.py`, `gedcom_import.py`,
//! `gedcom_masque.py`, `gedcom_texte.py`).

const WRAP_WIDTH: usize = 200;
const MASKED_PERSON_LABEL: &str = "Vivant /Masqué/";
const MASKED_NOTE_LABEL: &str = "[Texte masqué : mentionne une personne probablement vivante]";
const NO_SOURCE_LABEL: &str = "Sans source enregistrée";

const HEADER: [&str; 6] = [
    "0 HEAD",
    "1 SOUR recherche-genealogique",
    "1 GEDC",
    "2 VERS 5.5.1",
    "2 FORM LINEAGE-LINKED",
    "1 CHAR UTF-8",
];

// ---------------------------------------------------------------------------
// Public options and reports
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct ExportOptions {
    pub complete: bool,
    pub include_living: bool,
    pub include_journal: bool,
    pub include_documents: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            complete: true,
            include_living: false,
            include_journal: false,
            include_documents: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExportReport {
    pub output_path: PathBuf,
    pub persons: usize,
    pub masked: usize,
    pub families: usize,
    pub sources: usize,
    pub citations: usize,
    pub journal: usize,
    pub free_evidences: usize,
    pub missing_documents: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct ImportOptions {
    pub label: String,
    pub restore: bool,
    pub merge: bool,
    pub backup_before_write: bool,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            label: "Import GEDCOM".to_string(),
            restore: false,
            merge: false,
            backup_before_write: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub database_path: PathBuf,
    pub persons: usize,
    pub events: usize,
    pub relations: usize,
    pub sources: usize,
    pub restored_levels: bool,
    pub root_person_id: Option<PersonId>,
    pub backup_path: Option<PathBuf>,
    pub skipped_tags: Vec<(String, usize)>,
    pub warnings: Vec<String>,
    pub is_own_export: bool,
}


use std::path::PathBuf;

use crate::model::PersonId;

mod export;
mod import;
mod modele;
mod parser;
mod texte;

pub use export::export_gedcom;
pub use import::import_gedcom;
#[cfg(test)]
pub use parser::{parse_records, read_gedcom_text};
#[cfg(test)]
pub(crate) use texte::note_lines;

#[cfg(test)]
mod tests;
