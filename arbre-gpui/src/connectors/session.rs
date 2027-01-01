//! The sync state of one site, persisted in the `parametres` table under
//! `connecteur.<site>.<field>`, with the lifecycle of picsou's
//! SidecarSyncStatus: IDLE, QUEUED, RUNNING, SUCCESS, FAILED. A refused
//! transition is an internal error, as Java's IllegalStateException.

use std::{fmt, path::Path, time::Duration};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params};

use crate::services::validate_database;

use super::Site;

/// The lifecycle of one sync, stored in `parametres`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SyncStatus {
    Idle,
    Queued,
    Running,
    Success,
    Failed,
}

impl SyncStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "IDLE",
            Self::Queued => "QUEUED",
            Self::Running => "RUNNING",
            Self::Success => "SUCCESS",
            Self::Failed => "FAILED",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "IDLE" => Self::Idle,
            "QUEUED" => Self::Queued,
            "RUNNING" => Self::Running,
            "SUCCESS" => Self::Success,
            "FAILED" => Self::Failed,
            _ => return None,
        })
    }

    /// The transitions a sync may take; anything else is refused.
    pub fn can_move_to(self, next: Self) -> bool {
        use SyncStatus::*;
        matches!(
            (self, next),
            (Idle, Queued)
                | (Queued, Running)
                | (Queued, Idle)
                | (Queued, Failed)
                | (Running, Success)
                | (Running, Failed)
                | (Running, Idle)
                | (Success, Queued)
                | (Success, Idle)
                | (Failed, Queued)
                | (Failed, Idle)
        )
    }
}

impl fmt::Display for SyncStatus {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.as_str())
    }
}

/// One row of the site's sync state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteSession {
    pub site: Site,
    pub status: SyncStatus,
    pub last_started: Option<String>,
    pub last_completed: Option<String>,
    pub last_error: Option<String>,
    pub last_report: Option<String>,
}

fn param_key(site: Site, field: &str) -> String {
    format!("connecteur.{}.{field}", site.key())
}

impl SiteSession {
    pub fn new(site: Site) -> Self {
        Self {
            site,
            status: SyncStatus::Idle,
            last_started: None,
            last_completed: None,
            last_error: None,
            last_report: None,
        }
    }

    /// Moves the state machine; a transition it refuses changes nothing.
    pub fn move_to(&mut self, next: SyncStatus) -> Result<()> {
        if !self.status.can_move_to(next) {
            bail!(
                "Transition de synchro refusée pour {} : {} → {}",
                self.site.label(),
                self.status,
                next
            );
        }
        self.status = next;
        Ok(())
    }

    /// Reads the state from `parametres`; a base without the table, or without
    /// the site's rows, reads as a fresh idle session.
    pub fn load(connection: &Connection, site: Site) -> Result<Self> {
        let table = connection
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'parametres'",
                [],
                |_| Ok(()),
            )
            .optional()?;
        if table.is_none() {
            return Ok(Self::new(site));
        }
        let get = |field: &str| -> Result<Option<String>> {
            Ok(connection
                .query_row(
                    "SELECT valeur FROM parametres WHERE cle = ?1",
                    params![param_key(site, field)],
                    |row| row.get(0),
                )
                .optional()?)
        };
        Ok(Self {
            site,
            status: get("statut")?
                .as_deref()
                .and_then(SyncStatus::parse)
                .unwrap_or(SyncStatus::Idle),
            last_started: get("debut")?,
            last_completed: get("fin")?,
            last_error: get("erreur")?,
            last_report: get("rapport")?,
        })
    }

    /// Writes the whole state in one transaction; a `None` field removes its
    /// row rather than storing an empty string.
    pub fn save(&self, connection: &mut Connection) -> Result<()> {
        let tx = connection.transaction()?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS parametres (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL)",
        )?;
        let set = |tx: &Transaction, field: &str, value: Option<&str>| -> Result<()> {
            let key = param_key(self.site, field);
            match value {
                Some(value) => {
                    tx.execute(
                        "INSERT INTO parametres (cle, valeur) VALUES (?1, ?2)
                         ON CONFLICT(cle) DO UPDATE SET valeur = excluded.valeur",
                        params![key, value],
                    )?;
                }
                None => {
                    tx.execute("DELETE FROM parametres WHERE cle = ?1", params![key])?;
                }
            }
            Ok(())
        };
        set(&tx, "statut", Some(self.status.as_str()))?;
        set(&tx, "debut", self.last_started.as_deref())?;
        set(&tx, "fin", self.last_completed.as_deref())?;
        set(&tx, "erreur", self.last_error.as_deref())?;
        set(&tx, "rapport", self.last_report.as_deref())?;
        tx.commit()?;
        Ok(())
    }
}

/// Reads a site's state from a base file.
pub fn load_path(path: &Path, site: Site) -> Result<SiteSession> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("Impossible d’ouvrir {} en lecture", path.display()))?;
    SiteSession::load(&connection, site)
}

/// Writes a site's state to a base file.
pub fn save_path(session: &SiteSession, path: &Path) -> Result<()> {
    validate_database(path)?;
    let mut connection = Connection::open(path)
        .with_context(|| format!("Impossible d’ouvrir {} en écriture", path.display()))?;
    connection.execute_batch("PRAGMA foreign_keys = ON;")?;
    connection.busy_timeout(Duration::from_secs(5))?;
    session.save(&mut connection)
}

/// Au démarrage, un ancien `QUEUED`/`RUNNING` ne peut plus correspondre à un
/// worker de ce processus : la base a survécu à un redémarrage. On le marque
/// FAILED avec une erreur explicite au lieu de bloquer les gardes-fous pendant
/// des heures. Retourne `true` si un état a été récupéré.
pub fn recover_interrupted(path: &Path, site: Site) -> Result<bool> {
    let mut session = load_path(path, site)?;
    if !matches!(session.status, SyncStatus::Queued | SyncStatus::Running) {
        return Ok(false);
    }
    let ancien = session.status;
    session.move_to(SyncStatus::Failed)?;
    session.last_completed = Some(crate::services::now_iso());
    session.last_error = Some(format!(
        "Synchronisation {} interrompue par un redémarrage de l'application.",
        ancien.as_str().to_lowercase()
    ));
    save_path(&session, path)?;
    Ok(true)
}

/// Récupère tous les sites d'une base au démarrage.
pub fn recover_all(path: &Path) -> Result<Vec<Site>> {
    let mut recoveres = Vec::new();
    for site in Site::ALL {
        if recover_interrupted(path, site)? {
            recoveres.push(site);
        }
    }
    Ok(recoveres)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::SCHEMA_SQL;

    fn memory() -> Connection {
        let connection = Connection::open_in_memory().expect("in-memory base");
        connection.execute_batch(SCHEMA_SQL).expect("schema");
        connection
    }

    #[test]
    fn status_strings_are_stable() {
        // Stored in `parametres`: changing them would orphan existing states.
        for (status, text) in [
            (SyncStatus::Idle, "IDLE"),
            (SyncStatus::Queued, "QUEUED"),
            (SyncStatus::Running, "RUNNING"),
            (SyncStatus::Success, "SUCCESS"),
            (SyncStatus::Failed, "FAILED"),
        ] {
            assert_eq!(status.as_str(), text);
            assert_eq!(SyncStatus::parse(text), Some(status));
        }
        assert_eq!(SyncStatus::parse("idle"), None);
        assert_eq!(SyncStatus::parse(""), None);
    }

    #[test]
    fn transitions_are_validated() {
        use SyncStatus::*;
        assert!(Idle.can_move_to(Queued));
        assert!(!Idle.can_move_to(Running));
        assert!(!Idle.can_move_to(Success));
        assert!(Queued.can_move_to(Running));
        assert!(Queued.can_move_to(Idle));
        assert!(!Queued.can_move_to(Success));
        assert!(Running.can_move_to(Success));
        assert!(Running.can_move_to(Failed));
        assert!(!Running.can_move_to(Queued));
        assert!(Success.can_move_to(Queued));
        assert!(!Success.can_move_to(Running));
        assert!(Failed.can_move_to(Queued));
        assert!(!Failed.can_move_to(Success));
    }

    #[test]
    fn refused_transition_keeps_the_state() {
        let mut session = SiteSession::new(Site::Filae);
        assert!(session.move_to(SyncStatus::Running).is_err());
        assert_eq!(session.status, SyncStatus::Idle);
        session.move_to(SyncStatus::Queued).expect("idle → queued");
        session
            .move_to(SyncStatus::Running)
            .expect("queued → running");
        assert!(session.move_to(SyncStatus::Queued).is_err());
        assert_eq!(session.status, SyncStatus::Running);
    }

    #[test]
    fn session_round_trips_through_parametres() {
        let mut connection = memory();
        let mut session = SiteSession::new(Site::Filae);
        session.move_to(SyncStatus::Queued).expect("queued");
        session.move_to(SyncStatus::Running).expect("running");
        session.last_started = Some("2026-12-26T10:00:00Z".to_string());
        session.save(&mut connection).expect("save");

        let loaded = SiteSession::load(&connection, Site::Filae).expect("load");
        assert_eq!(loaded.status, SyncStatus::Running);
        assert_eq!(loaded.last_started.as_deref(), Some("2026-12-26T10:00:00Z"));
        assert_eq!(loaded.last_completed, None);

        // The other site's rows are untouched.
        let other = SiteSession::load(&connection, Site::Geneanet).expect("load other");
        assert_eq!(other, SiteSession::new(Site::Geneanet));
    }

    #[test]
    fn clearing_a_field_removes_its_row() {
        let mut connection = memory();
        let mut session = SiteSession::new(Site::Geneanet);
        session.last_error = Some("captcha".to_string());
        session.save(&mut connection).expect("save");
        assert_eq!(
            SiteSession::load(&connection, Site::Geneanet)
                .expect("load")
                .last_error
                .as_deref(),
            Some("captcha")
        );
        session.last_error = None;
        session.save(&mut connection).expect("save again");
        let loaded = SiteSession::load(&connection, Site::Geneanet).expect("load");
        assert_eq!(loaded.last_error, None);
        let rows: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM parametres WHERE cle LIKE 'connecteur.geneanet.%'",
                [],
                |row| row.get(0),
            )
            .expect("count");
        // Only the status row remains.
        assert_eq!(rows, 1);
    }

    #[test]
    fn unknown_status_reads_as_idle() {
        let connection = memory();
        connection
            .execute(
                "INSERT INTO parametres (cle, valeur) VALUES ('connecteur.filae.statut', 'BOGUS')",
                [],
            )
            .expect("insert");
        let loaded = SiteSession::load(&connection, Site::Filae).expect("load");
        assert_eq!(loaded.status, SyncStatus::Idle);
    }

    #[test]
    fn recovery_marks_an_interrupted_sync_as_failed() {
        let uniques = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "arbre-recovery-test-{}-{uniques}.db",
            std::process::id()
        ));
        crate::services::create_database(&path, None).expect("base");
        let mut session = SiteSession::new(Site::Filae);
        session.move_to(SyncStatus::Queued).expect("queued");
        session.move_to(SyncStatus::Running).expect("running");
        save_path(&session, &path).expect("save running");

        assert!(recover_interrupted(&path, Site::Filae).expect("recovery"));
        let loaded = load_path(&path, Site::Filae).expect("loaded");
        assert_eq!(loaded.status, SyncStatus::Failed);
        assert!(
            loaded
                .last_error
                .as_deref()
                .unwrap_or_default()
                .contains("redémarrage")
        );
        assert!(!recover_interrupted(&path, Site::Filae).expect("second recovery"));
        let _ = std::fs::remove_file(path);
    }
}
