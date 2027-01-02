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

/// Places, stories and their proofs, on top of `SCHEMA_SQL`.
pub const SCHEMA_V0150_SQL: &str = include_str!("../data/schema_v0150.sql");

/// Creates every table of the current schema.
pub fn apply_schema(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(SCHEMA_SQL)?;
    connection.execute_batch(SCHEMA_V0150_SQL)
}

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

/// Add the extension of a new file when none was typed.
pub fn ensure_extension(path: &Path, extension: &str) -> PathBuf {
    if path.extension().is_none() {
        path.with_extension(extension)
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
    connection
        .execute_batch("PRAGMA foreign_keys = ON;")
        .context("Impossible d’activer les clés étrangères")?;
    let tx = connection
        .transaction()
        .context("Impossible d’ouvrir la transaction de création")?;
    apply_schema(&tx).context("Impossible d’appliquer le schéma")?;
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

/// Copy any SQLite database without requiring the arbre-gpui schema.
///
/// The catalog of online documents is a separate database and has no `persons`
/// table. This variant checks SQLite integrity before and after `VACUUM INTO`,
/// while keeping the same atomic installation as `backup_database`.
pub fn backup_sqlite(source: &Path, destination: &Path) -> Result<Option<PathBuf>> {
    if !source.is_file() {
        bail!("Fichier introuvable : {}", source.display());
    }
    if same_file(source, destination) {
        bail!("La copie doit porter un autre nom que la base elle-même.");
    }
    let draft = draft_path(destination)?;
    let copied = copy_sqlite(source, &draft);
    finish_draft(&draft, destination, copied)
}

fn copy_sqlite(source: &Path, draft: &Path) -> Result<()> {
    let original = open_read_only(source)?;
    let etat: String = original
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .context("contrôle d’intégrité de la base source")?;
    if etat != "ok" {
        bail!("La base source est incohérente : {etat}");
    }
    let target = draft
        .to_str()
        .context("Nom de fichier non pris en charge")?;
    original
        .execute("VACUUM INTO ?1", params![target])
        .context("Impossible de copier la base SQLite")?;
    let copy = open_read_only(draft)?;
    let etat: String = copy
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .context("contrôle d’intégrité de la copie")?;
    if etat != "ok" {
        bail!("La copie SQLite est incomplète : {etat}");
    }
    Ok(())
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

/// Write a whole file, or leave the previous one untouched.
pub fn write_atomically(path: &Path, contents: &str) -> Result<()> {
    write_checked(path, contents, |_| Ok(()))
}

/// Same, once `check` has accepted the provisional file.
pub fn write_checked(
    path: &Path,
    contents: &str,
    check: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .with_context(|| format!("Impossible de créer le dossier {}", parent.display()))?;
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("fichier");
    let draft = path.with_file_name(format!(".{name}.provisoire"));
    let result = fs::write(&draft, contents)
        .with_context(|| format!("Impossible d’écrire {}", draft.display()))
        .and_then(|()| check(&draft))
        .and_then(|()| {
            // `fs::rename` replaces an existing file, on Windows too.
            fs::rename(&draft, path)
                .with_context(|| format!("Impossible de remplacer {}", path.display()))
        });
    if result.is_err() {
        let _ = fs::remove_file(&draft);
    }
    result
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
    connection
        .execute_batch("PRAGMA foreign_keys = ON;")
        .context("Impossible d’activer les clés étrangères")?;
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
    now_iso()[..10].to_string()
}

/// Return current UTC timestamp as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn now_iso() -> String {
    let now = SimpleDateTime::now_utc();
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        now.year, now.month, now.day, now.hour, now.minute, now.second
    )
}

/// Secondes epoch UTC maintenant.
pub fn now_epoch() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Parse `YYYY-MM-DDTHH:MM:SSZ` (le format de `now_iso`) en secondes epoch
/// UTC. Retourne None si le format ou les valeurs sont invalides.
pub fn epoch_from_iso(texte: &str) -> Option<i64> {
    let (date, heure) = texte.strip_suffix('Z')?.split_once('T')?;
    let mut parties = date.split('-');
    let year: i32 = parties.next()?.parse().ok()?;
    let month: u32 = parties.next()?.parse().ok()?;
    let day: u32 = parties.next()?.parse().ok()?;
    if parties.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut hms = heure.split(':');
    let hour: i64 = hms.next()?.parse().ok()?;
    let minute: i64 = hms.next()?.parse().ok()?;
    let second: i64 = hms.next()?.parse().ok()?;
    if hms.next().is_some()
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=59).contains(&second)
    {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second)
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

/// Simple UTC/local timestamp breakdown for GFS backup rotation (S6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SimpleDateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl SimpleDateTime {
    pub fn now_utc() -> Self {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let days = (secs / 86_400) as i64;
        let day_secs = secs % 86_400;
        let (year, month, day) = civil_from_days(days);
        Self {
            year: year as i32,
            month,
            day,
            hour: (day_secs / 3_600) as u32,
            minute: ((day_secs % 3_600) / 60) as u32,
            second: (day_secs % 60) as u32,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BackupRotationReport {
    pub kept: Vec<PathBuf>,
    pub to_delete: Vec<PathBuf>,
}

/// Analyze `folder` using the GFS retention policy from `scripts/rotation_sauvegardes.py`:
/// - current day: 1/hour (most recent)
/// - current ISO week: 1/day
/// - current month: 1/ISO week
/// - current year: 1/month
/// - previous years: 1/year
///
/// Files named `arbre_*.db` and `documents_*.db` participate, in separate
/// retention families; the canonical databases and other names are ignored.
pub fn analyze_backup_rotation(folder: &Path, now: SimpleDateTime) -> Result<BackupRotationReport> {
    let mut report = BackupRotationReport::default();
    if !folder.is_dir() {
        return Ok(report);
    }
    let mut buckets: std::collections::BTreeMap<(u8, String), Vec<(SimpleDateTime, PathBuf)>> =
        std::collections::BTreeMap::new();
    for entry in fs::read_dir(folder)
        .with_context(|| format!("Impossible de lire le dossier {}", folder.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("db") {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let famille = if name.starts_with("arbre_") {
            "arbre"
        } else if name.starts_with("documents_") {
            "documents"
        } else {
            continue;
        };
        if name == "arbre.db" || name == "documents.db" {
            continue;
        }
        let Some(dt) = parse_backup_filename_date(name) else {
            continue;
        };
        let (niveau, periode) = gfs_bucket_key(dt, now);
        buckets
            .entry((niveau, format!("{famille}:{periode}")))
            .or_default()
            .push((dt, path));
    }
    for (_, mut items) in buckets {
        items.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        if let Some((_, newest)) = items.pop() {
            report.kept.push(newest);
        }
        for (_, old) in items {
            report.to_delete.push(old);
        }
    }
    Ok(report)
}

fn parse_backup_filename_date(name: &str) -> Option<SimpleDateTime> {
    let bytes = name.as_bytes();
    for start in 0..bytes.len() {
        if start + 8 > bytes.len() {
            break;
        }
        let is_20xx = bytes[start] == b'2'
            && bytes[start + 1] == b'0'
            && bytes[start..start + 8].iter().all(u8::is_ascii_digit);
        if !is_20xx {
            continue;
        }
        let year: i32 = name[start..start + 4].parse().ok()?;
        let month: u32 = name[start + 4..start + 6].parse().ok()?;
        let day: u32 = name[start + 6..start + 8].parse().ok()?;
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            continue;
        }
        let (mut hour, mut minute, mut second) = (0, 0, 0);
        if start + 15 <= bytes.len()
            && (bytes[start + 8] == b'_' || bytes[start + 8] == b'-')
            && bytes[start + 9..start + 15].iter().all(u8::is_ascii_digit)
        {
            hour = name[start + 9..start + 11].parse().ok()?;
            minute = name[start + 11..start + 13].parse().ok()?;
            second = name[start + 13..start + 15].parse().ok()?;
        }
        return Some(SimpleDateTime {
            year,
            month,
            day,
            hour,
            minute,
            second,
        });
    }
    None
}

fn gfs_bucket_key(dt: SimpleDateTime, now: SimpleDateTime) -> (u8, String) {
    if dt.year == now.year && dt.month == now.month && dt.day == now.day {
        return (
            0,
            format!(
                "{:04}-{:02}-{:02} {:02}",
                dt.year, dt.month, dt.day, dt.hour
            ),
        );
    }
    let (ny, nw) = iso_week(now.year, now.month, now.day);
    let (dy, dw) = iso_week(dt.year, dt.month, dt.day);
    if (dy, dw) == (ny, nw) {
        return (1, format!("{:04}-{:02}-{:02}", dt.year, dt.month, dt.day));
    }
    if dt.year == now.year && dt.month == now.month {
        return (2, format!("{dy:04}-S{dw:02}"));
    }
    if dt.year == now.year {
        return (3, format!("{:04}-{:02}", dt.year, dt.month));
    }
    (4, format!("{:04}", dt.year))
}

/// Convert Gregorian date to days since Unix epoch (Howard Hinnant).
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

/// ISO-8601 week `(iso_year, iso_week)` for a Gregorian date.
fn iso_week(year: i32, month: u32, day: u32) -> (i32, u32) {
    let days = days_from_civil(year, month, day);
    // 1970-01-01 was Thursday (ISO weekday 4).
    let weekday = (days + 3).rem_euclid(7) + 1;
    let thursday = days + (4 - weekday);
    let (iso_year, _, _) = civil_from_days(thursday);
    let jan4 = days_from_civil(iso_year as i32, 1, 4);
    let jan4_wd = (jan4 + 3).rem_euclid(7) + 1;
    let week1_mon = jan4 - (jan4_wd - 1);
    let week = ((days - week1_mon) / 7 + 1) as u32;
    (iso_year as i32, week)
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
        for (name, embedded) in [
            ("schema.sql", SCHEMA_SQL),
            ("schema_v0150.sql", SCHEMA_V0150_SQL),
        ] {
            let skill_schema = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../recherche-genealogique/scripts")
                .join(name);
            if skill_schema.is_file() {
                let expected = fs::read_to_string(&skill_schema).expect("read skill schema");
                let norm = |s: &str| s.replace("\r\n", "\n");
                assert_eq!(norm(embedded), norm(&expected), "{name}");
            }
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
    fn ensure_extension_adds_db_when_missing() {
        assert_eq!(
            ensure_extension(Path::new("famille"), "db"),
            PathBuf::from("famille.db")
        );
        assert_eq!(
            ensure_extension(Path::new("famille.sqlite"), "db"),
            PathBuf::from("famille.sqlite")
        );
    }

    #[test]
    fn civil_date_conversion_matches_epoch_and_known_date() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_447), (2025, 12, 25));
    }

    #[test]
    fn epoch_from_iso_parses_now_iso_format() {
        assert_eq!(epoch_from_iso("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(epoch_from_iso("1970-01-02T00:00:00Z"), Some(86_400));
        assert_eq!(epoch_from_iso("1970-01-01T01:00:00Z"), Some(3_600));
        // Aller-retour avec now_iso : à la seconde près.
        let aller_retour = epoch_from_iso(&now_iso()).unwrap();
        assert!((now_epoch() - aller_retour).abs() <= 1);
    }

    #[test]
    fn epoch_from_iso_rejette_les_formats_invalides() {
        for invalide in [
            "",
            "2026-12-31",
            "2026-12-31T10:00:00",  // pas de Z
            "2026-13-01T00:00:00Z", // mois invalide
            "2026-12-32T00:00:00Z", // jour invalide
            "2026-12-31T24:00:00Z", // heure invalide
            "2026-12-31T10:60:00Z", // minute invalide
            "2026-12-31T10:00:60Z", // seconde invalide
            "2026-12-31T10:00:00Zjunk",
            "pas une date",
        ] {
            assert_eq!(epoch_from_iso(invalide), None, "{invalide}");
        }
    }

    #[test]
    fn backup_rotation_matches_gfs_policy() {
        let dir = std::env::temp_dir().join(format!("arbre-gpui-rotation-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create dir");
        for name in [
            "arbre.db",
            "brouillon.db",
            "arbre_20261225_100100.db",
            "arbre_20261225_104500.db",
            "arbre_20261223_090000.db",
            "arbre_20261223_180000.db",
            "arbre_20261201_080000.db",
            "arbre_20261203_080000.db",
            "arbre_20260510_080000.db",
            "arbre_20260520_080000.db",
            "arbre_20240101_080000.db",
            "arbre_20240701_080000.db",
        ] {
            fs::write(dir.join(name), b"x").expect("write fixture");
        }
        let now = SimpleDateTime {
            year: 2026,
            month: 12,
            day: 25,
            hour: 12,
            minute: 0,
            second: 0,
        };
        let report = analyze_backup_rotation(&dir, now).expect("analyze");
        assert_eq!(report.kept.len(), 5);
        assert_eq!(report.to_delete.len(), 5);
        assert!(
            report
                .kept
                .iter()
                .any(|p| p.ends_with("arbre_20261225_104500.db"))
        );
        assert!(
            report
                .kept
                .iter()
                .any(|p| p.ends_with("arbre_20261223_180000.db"))
        );
        assert!(
            report
                .kept
                .iter()
                .any(|p| p.ends_with("arbre_20240701_080000.db"))
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_rotation_separe_les_familles_arbre_et_documents() {
        let dir = std::env::temp_dir().join(format!(
            "arbre-gpui-rotation-documents-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create dir");
        for name in [
            "arbre_20261225_100000.db",
            "arbre_20261225_103000.db",
            "documents_20261225_100000.db",
            "documents_20261225_103000.db",
        ] {
            fs::write(dir.join(name), b"x").expect("write fixture");
        }
        let now = SimpleDateTime {
            year: 2026,
            month: 12,
            day: 25,
            hour: 12,
            minute: 0,
            second: 0,
        };
        let report = analyze_backup_rotation(&dir, now).expect("analyze");
        assert_eq!(report.kept.len(), 2);
        assert_eq!(report.to_delete.len(), 2);
        assert!(
            report
                .kept
                .iter()
                .any(|path| path.ends_with("arbre_20261225_103000.db"))
        );
        assert!(
            report
                .kept
                .iter()
                .any(|path| path.ends_with("documents_20261225_103000.db"))
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
