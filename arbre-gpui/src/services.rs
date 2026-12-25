//! Explicit database write services (creation, validation, root person) kept
//! separate from the read-only `Tree` snapshot.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags, params};

use crate::model::PersonId;

pub const SCHEMA_SQL: &str = include_str!("../data/schema.sql");

pub const REQUIRED_TABLES: [&str; 8] = [
    "persons",
    "sources",
    "events",
    "relations",
    "evidence",
    "research_log",
    "help_requests",
    "parametres",
];

/// Ensure a new database path uses the `.db` extension when none is provided.
pub fn ensure_db_extension(path: &Path) -> PathBuf {
    if path.extension().is_none() {
        path.with_extension("db")
    } else {
        path.to_path_buf()
    }
}

/// Check that `path` is a readable SQLite database containing all 8 required
/// tables from `schema.sql`.
pub fn validate_database(path: &Path) -> Result<()> {
    if !path.is_file() {
        bail!("Fichier introuvable : {}", path.display());
    }
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("Impossible d’ouvrir {} comme base SQLite", path.display()))?;
    let mut statement = connection
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .with_context(|| {
            format!(
                "Ce fichier n’est pas une base SQLite valide : {}",
                path.display()
            )
        })?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))
        .with_context(|| {
            format!(
                "Ce fichier n’est pas une base SQLite valide : {}",
                path.display()
            )
        })?;
    let mut found = HashSet::new();
    for row in rows {
        found.insert(row?);
    }
    let missing: Vec<&str> = REQUIRED_TABLES
        .iter()
        .copied()
        .filter(|table| !found.contains(*table))
        .collect();
    if !missing.is_empty() {
        bail!(
            "Le fichier {} n’est pas une base arbre-gpui valide (tables manquantes : {})",
            path.display(),
            missing.join(", ")
        );
    }
    Ok(())
}

/// Create a new SQLite database initialized with the embedded `schema.sql` in a
/// single transaction and record a creation entry in `research_log`.
///
/// Refuses to overwrite an existing file unless `overwrite` is explicitly true.
pub fn create_database(path: &Path, overwrite: bool) -> Result<()> {
    if path.exists() && !overwrite {
        bail!(
            "Le fichier {} existe déjà. Confirmation requise pour l’écraser.",
            path.display()
        );
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .with_context(|| format!("Impossible de créer le dossier {}", parent.display()))?;
    }
    if path.exists() && overwrite {
        fs::remove_file(path)
            .with_context(|| format!("Impossible de remplacer {}", path.display()))?;
    }
    let mut connection = Connection::open(path)
        .with_context(|| format!("Impossible de créer la base {}", path.display()))?;
    let tx = connection
        .transaction()
        .context("Impossible d’ouvrir la transaction de création")?;
    tx.execute_batch(SCHEMA_SQL)
        .context("Impossible d’appliquer schema.sql")?;
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("arbre.db");
    let date = today_iso();
    tx.execute(
        "INSERT INTO research_log (searched_on, base, query, period, result, next_step)
         VALUES (?1, 'arbre-gpui', ?2, '', ?3, '')",
        params![
            date,
            format!("Création de la base {name}"),
            format!("Création de la base {name} le {date} via arbre-gpui"),
        ],
    )
    .context("Impossible d’écrire dans research_log")?;
    tx.commit()
        .context("Impossible de valider la transaction de création")?;
    Ok(())
}

/// Persist `parametres.racine_person_id` and log the change in `research_log`.
pub fn set_root_person_id(path: &Path, person_id: PersonId) -> Result<()> {
    validate_database(path)?;
    let mut connection = Connection::open(path)
        .with_context(|| format!("Impossible d’ouvrir {} en écriture", path.display()))?;
    let tx = connection
        .transaction()
        .context("Impossible d’ouvrir la transaction")?;
    let full_name: String = tx
        .query_row(
            "SELECT full_name FROM persons WHERE id = ?1",
            params![person_id],
            |row| row.get(0),
        )
        .with_context(|| format!("La personne n° {person_id} n’existe pas dans la base"))?;
    tx.execute(
        "INSERT INTO parametres (cle, valeur) VALUES ('racine_person_id', ?1)
         ON CONFLICT(cle) DO UPDATE SET valeur = excluded.valeur",
        params![person_id.to_string()],
    )
    .context("Impossible d’enregistrer racine_person_id")?;
    let date = today_iso();
    tx.execute(
        "INSERT INTO research_log (searched_on, base, query, period, result, next_step)
         VALUES (?1, 'arbre-gpui', ?2, '', ?3, '')",
        params![
            date,
            "Définition de la personne racine",
            format!("racine_person_id = {person_id} ({full_name})"),
        ],
    )
    .context("Impossible d’écrire dans research_log")?;
    tx.commit()
        .context("Impossible de valider la transaction")?;
    Ok(())
}

/// Return current UTC date as `YYYY-MM-DD`.
pub fn today_iso() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Return current UTC timestamp as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn now_iso() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let day_secs = secs % 86_400;
    let hour = day_secs / 3_600;
    let minute = (day_secs % 3_600) / 60;
    let second = day_secs % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Howard Hinnant's algorithm converting days since 1970-01-01 to (Y, M, D).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Tree;

    fn temp_db_path(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("arbre-gpui-services-{}-{name}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        dir.join("test.db")
    }

    #[test]
    fn embedded_schema_matches_skill_schema() {
        let skill_schema = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../recherche-genealogique/scripts/schema.sql");
        if skill_schema.is_file() {
            let expected = fs::read_to_string(&skill_schema).expect("read skill schema");
            let norm = |s: &str| s.replace("\r\n", "\n");
            assert_eq!(norm(SCHEMA_SQL), norm(&expected));
        }
        for table in REQUIRED_TABLES {
            assert!(
                SCHEMA_SQL.contains(&format!("CREATE TABLE IF NOT EXISTS {table}")),
                "missing table {table} in embedded schema"
            );
        }
    }

    #[test]
    fn create_database_builds_valid_empty_schema_and_logs() {
        let path = temp_db_path("create");
        let _ = fs::remove_file(&path);
        create_database(&path, false).expect("create db");
        validate_database(&path).expect("validate db");

        let tree = Tree::load(&path).expect("load empty db");
        assert!(tree.is_empty());
        assert_eq!(tree.len(), 0);

        let conn = Connection::open(&path).expect("open db");
        let log_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM research_log", [], |row| row.get(0))
            .expect("count log");
        assert_eq!(log_count, 1);

        // Must refuse silent overwrite.
        assert!(create_database(&path, false).is_err());

        let _ = fs::remove_dir_all(path.parent().expect("parent"));
    }

    #[test]
    fn validate_database_rejects_non_sqlite_and_incomplete_db() {
        let path = temp_db_path("invalid");
        fs::write(&path, b"pas une base sqlite").expect("write garbage");
        assert!(validate_database(&path).is_err());

        let _ = fs::remove_file(&path);
        let conn = Connection::open(&path).expect("create partial db");
        conn.execute("CREATE TABLE persons (id INTEGER PRIMARY KEY)", [])
            .expect("create table");
        drop(conn);
        assert!(validate_database(&path).is_err());

        let _ = fs::remove_dir_all(path.parent().expect("parent"));
    }

    #[test]
    fn set_root_person_id_persists_in_parametres() {
        let path = temp_db_path("root");
        let _ = fs::remove_file(&path);
        create_database(&path, false).expect("create db");
        let conn = Connection::open(&path).expect("open db");
        conn.execute(
            "INSERT INTO persons (id, full_name) VALUES (7, 'Jeanne Dupont')",
            [],
        )
        .expect("insert person");
        drop(conn);

        set_root_person_id(&path, 7).expect("set root");
        let tree = Tree::load(&path).expect("reload tree");
        assert_eq!(tree.default_racine(), Some(7));
        assert!(set_root_person_id(&path, 999).is_err());

        let _ = fs::remove_dir_all(path.parent().expect("parent"));
    }

    #[test]
    fn ensure_db_extension_adds_db_when_missing() {
        assert_eq!(
            ensure_db_extension(Path::new("famille")),
            PathBuf::from("famille.db")
        );
        assert_eq!(
            ensure_db_extension(Path::new("famille.sqlite")),
            PathBuf::from("famille.sqlite")
        );
    }

    #[test]
    fn civil_date_conversion_matches_epoch_and_known_date() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_447), (2025, 12, 25));
    }
}
