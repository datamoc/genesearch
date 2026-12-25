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

/// `parametres` is absent from older databases and created when needed.
pub const REQUIRED_TABLES: [&str; 7] = [
    "persons",
    "sources",
    "events",
    "relations",
    "evidence",
    "research_log",
    "help_requests",
];

/// Ensure a new database path uses the `.db` extension when none is provided.
pub fn ensure_db_extension(path: &Path) -> PathBuf {
    if path.extension().is_none() {
        path.with_extension("db")
    } else {
        path.to_path_buf()
    }
}

/// Check that `path` is a readable SQLite database containing the required
/// tables of `schema.sql`.
pub fn validate_database(path: &Path) -> Result<()> {
    if !path.is_file() {
        bail!("Fichier introuvable : {}", path.display());
    }
    let connection = open_read_only(path)?;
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

/// Create an empty database. Returns the new path of the file it replaced, if any.
///
/// The database is built beside the destination and put in place only once
/// complete: a failure leaves the previous file untouched, and a replaced file
/// is renamed, never deleted. The database being displayed is refused.
pub fn create_database(path: &Path, displayed: Option<&Path>) -> Result<Option<PathBuf>> {
    if displayed.is_some_and(|open| same_file(open, path)) {
        bail!("Cette base est ouverte dans l’application : choisissez un autre nom.");
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .with_context(|| format!("Impossible de créer le dossier {}", parent.display()))?;
    }
    let draft = draft_path(path)?;
    let built = build_empty_database(&draft, path);
    finish_draft(&draft, path, built)
}

fn build_empty_database(draft: &Path, path: &Path) -> Result<()> {
    let mut connection = Connection::open(draft)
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
        .context("Impossible de valider la transaction de création")
}

/// Copy a database, even while another program is writing to it: SQLite makes a
/// consistent snapshot, which is checked before being put in place.
/// Returns the new path of the file it replaced, if any.
pub fn backup_database(source: &Path, destination: &Path) -> Result<Option<PathBuf>> {
    validate_database(source)?;
    if same_file(source, destination) {
        bail!("La copie doit porter un autre nom que la base elle-même.");
    }
    let draft = draft_path(destination)?;
    let copied = copy_database(source, &draft);
    finish_draft(&draft, destination, copied)
}

fn copy_database(source: &Path, draft: &Path) -> Result<()> {
    let count = |connection: &Connection| -> rusqlite::Result<i64> {
        connection.query_row("SELECT COUNT(*) FROM persons", [], |row| row.get(0))
    };
    let original = open_read_only(source)?;
    let target = draft
        .to_str()
        .context("Nom de fichier non pris en charge")?;
    let expected = count(&original)?;
    original
        .execute("VACUUM INTO ?1", params![target])
        .context("Impossible de copier la base")?;
    let copy = open_read_only(draft)?;
    let state: String = copy.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    if state != "ok" || count(&copy)? < expected {
        bail!("La copie est incomplète : elle n’a pas été gardée ({state}).");
    }
    Ok(())
}

fn open_read_only(path: &Path) -> Result<Connection> {
    Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("Impossible d’ouvrir {} comme base SQLite", path.display()))
}

/// Path of the file being prepared beside `path`; removes one left by a crash.
fn draft_path(path: &Path) -> Result<PathBuf> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("Nom de fichier absent ou non pris en charge")?;
    let draft = path.with_file_name(format!(".{name}.en-preparation"));
    if draft.exists() {
        fs::remove_file(&draft)
            .with_context(|| format!("Impossible de retirer {}", draft.display()))?;
    }
    Ok(draft)
}

/// Put a prepared file in place, or drop it when its preparation failed.
fn finish_draft(draft: &Path, path: &Path, prepared: Result<()>) -> Result<Option<PathBuf>> {
    let result = prepared.and_then(|()| install(draft, path));
    if result.is_err() {
        let _ = fs::remove_file(draft);
    }
    result
}

fn install(draft: &Path, path: &Path) -> Result<Option<PathBuf>> {
    if !path.exists() {
        fs::rename(draft, path)
            .with_context(|| format!("Impossible d’écrire {}", path.display()))?;
        return Ok(None);
    }
    // These files hold recent changes: renaming the database alone would lose them.
    for suffix in ["-wal", "-journal"] {
        if sidecar(path, suffix).exists() {
            bail!(
                "{} est utilisé par un autre programme. Fermez-le, puis recommencez.",
                path.display()
            );
        }
    }
    let kept = kept_path(path);
    fs::rename(path, &kept)
        .with_context(|| format!("Impossible de mettre de côté {}", path.display()))?;
    if let Err(error) = fs::rename(draft, path) {
        let _ = fs::rename(&kept, path);
        return Err(error).with_context(|| format!("Impossible d’écrire {}", path.display()));
    }
    Ok(Some(kept))
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Unused name for a replaced file: `arbre.avant-remplacement-20261225-164500.db`.
fn kept_path(path: &Path) -> PathBuf {
    let text = |part: Option<&std::ffi::OsStr>| {
        part.and_then(|part| part.to_str())
            .unwrap_or("db")
            .to_string()
    };
    let (stem, extension) = (text(path.file_stem()), text(path.extension()));
    let stamp: String = now_iso()
        .replace('T', "_")
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '_')
        .collect::<String>()
        .replace('_', "-");
    (0..)
        .map(|n| match n {
            0 => format!("{stem}.avant-remplacement-{stamp}.{extension}"),
            _ => format!("{stem}.avant-remplacement-{stamp}-{n}.{extension}"),
        })
        .map(|name| path.with_file_name(name))
        .find(|candidate| !candidate.exists())
        .expect("an unused name exists")
}

fn same_file(left: &Path, right: &Path) -> bool {
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

/// State of a database on disk, to notice changes made by other programs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiskState([Option<(SystemTime, u64)>; 2]);

pub fn disk_state(path: &Path) -> DiskState {
    let state = |path: &Path| {
        let metadata = fs::metadata(path).ok()?;
        // An empty -wal file comes and goes with mere readers.
        (metadata.len() > 0).then_some((metadata.modified().ok()?, metadata.len()))
    };
    DiskState([state(path), state(&sidecar(path, "-wal"))])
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
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS parametres (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL)",
    )
    .context("Impossible de préparer la table parametres")?;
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
        for table in REQUIRED_TABLES.into_iter().chain(["parametres"]) {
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
        assert_eq!(create_database(&path, None).expect("create db"), None);
        validate_database(&path).expect("validate db");

        let tree = Tree::load(&path).expect("load empty db");
        assert!(tree.is_empty());
        assert_eq!(tree.len(), 0);

        let conn = Connection::open(&path).expect("open db");
        let log_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM research_log", [], |row| row.get(0))
            .expect("count log");
        assert_eq!(log_count, 1);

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
        create_database(&path, None).expect("create db");
        let conn = Connection::open(&path).expect("open db");
        // Older databases have no `parametres` table: they stay readable.
        conn.execute("DROP TABLE parametres", []).expect("drop");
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

    fn add_person(path: &Path) {
        Connection::open(path)
            .and_then(|conn| {
                conn.execute("INSERT INTO persons (full_name) VALUES ('Luc Test')", [])
            })
            .expect("insert person");
    }

    #[test]
    fn replacing_a_database_keeps_the_old_one() {
        let path = temp_db_path("replace");
        let folder = path.parent().expect("parent").to_path_buf();
        create_database(&path, None).expect("create db");
        add_person(&path);

        assert!(create_database(&path, Some(&path)).is_err());
        assert_eq!(Tree::load(&path).expect("untouched").len(), 1);

        // Unsaved changes of another program: nothing moves.
        let journal = sidecar(&path, "-journal");
        fs::write(&journal, b"x").expect("write journal");
        assert!(create_database(&path, None).is_err());
        fs::remove_file(&journal).expect("remove journal");
        assert_eq!(Tree::load(&path).expect("untouched").len(), 1);

        let kept = create_database(&path, None).expect("replace");
        assert_eq!(Tree::load(&path).expect("new").len(), 0);
        assert_eq!(Tree::load(&kept.expect("kept")).expect("old").len(), 1);
        assert_eq!(fs::read_dir(&folder).expect("folder").count(), 2);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn backup_is_complete_and_never_overwrites_the_source() {
        let path = temp_db_path("backup");
        create_database(&path, None).expect("create db");
        add_person(&path);
        let before = disk_state(&path);
        let copy = path.with_file_name("l’été.db");
        assert_eq!(backup_database(&path, &copy).expect("backup"), None);
        assert_eq!(Tree::load(&copy).expect("copy").len(), 1);
        assert_eq!(disk_state(&path), before);
        assert!(backup_database(&path, &path).is_err());

        add_person(&path);
        assert_ne!(disk_state(&path), before);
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
