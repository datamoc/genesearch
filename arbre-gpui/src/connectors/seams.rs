//! The narrow calls the connectors make into services the rest of the
//! application owns — privacy and the proof journal — with the defaults the
//! application actually uses, the way picsou's `seams.rs` opens plug-in points
//! with no-op defaults.

use std::{path::Path, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use rusqlite::{Connection, params};

use crate::{
    model::{PersonId, Tree},
    services::{today_iso, validate_database},
};

use super::Site;

/// Who may leave the local base for a site.
pub trait PrivacyGate: Send + Sync {
    fn may_send(&self, tree: &Tree, person: PersonId) -> bool;
}

/// The default gate: the rule the Filae connector already applies — nobody
/// born after 1900 without a level-A proven death in the base, and nobody
/// probably alive, leaves the base (rule updated on 2026-12-31).
pub struct DefaultPrivacyGate;

impl PrivacyGate for DefaultPrivacyGate {
    fn may_send(&self, tree: &Tree, person: PersonId) -> bool {
        crate::filae::may_be_sent(tree, person)
    }
}

/// The direction of an exchanged fact, for the journal's wording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    ToSite,
    ToBase,
}

/// One exchanged fact, as the journal describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exchange {
    pub direction: Direction,
    pub person: PersonId,
    pub kind: String,
    pub before: String,
    pub after: String,
}

/// Where an exchanged fact is written down: the research journal.
pub trait ProofSink: Send + Sync {
    fn log_change(&self, db_path: &Path, site: Site, exchange: &Exchange) -> Result<()>;
}

/// The default sink: one `research_log` line, as `filae::log_change` writes.
pub struct DefaultProofSink;

impl ProofSink for DefaultProofSink {
    fn log_change(&self, db_path: &Path, site: Site, exchange: &Exchange) -> Result<()> {
        validate_database(db_path)?;
        let mut connection = Connection::open(db_path)
            .with_context(|| format!("Impossible d’ouvrir {} en écriture", db_path.display()))?;
        connection.execute_batch("PRAGMA foreign_keys = ON;")?;
        connection.busy_timeout(Duration::from_secs(5))?;
        let tx = connection.transaction()?;
        let (from, to) = match exchange.direction {
            Direction::ToSite => ("base", site.label()),
            Direction::ToBase => (site.label(), "base"),
        };
        tx.execute(
            "INSERT INTO research_log (searched_on, base, query, period, result, next_step)
             VALUES (?1, ?2, ?3, '', ?4, '')",
            params![
                today_iso(),
                site.label(),
                format!("n° {}, {}", exchange.person, exchange.kind),
                format!(
                    "{from} → {to} : {} devient {}",
                    exchange.before, exchange.after
                )
            ],
        )?;
        tx.commit()?;
        Ok(())
    }
}

/// The connectors' plug-in points, held by the app as its `connectors.seams`.
pub struct Seams {
    pub privacy: Arc<dyn PrivacyGate>,
    pub proofs: Arc<dyn ProofSink>,
}

impl Default for Seams {
    fn default() -> Self {
        Self {
            privacy: Arc::new(DefaultPrivacyGate),
            proofs: Arc::new(DefaultProofSink),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use rusqlite::OpenFlags;

    use crate::services::create_database;

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_base() -> PathBuf {
        let unique = COUNTER.fetch_add(1, Ordering::SeqCst);
        std::env::temp_dir().join(format!(
            "arbre-gpui-connecteurs-test-{}-{unique}.db",
            std::process::id()
        ))
    }

    /// A base with one deceased person, one born recently and one undated.
    fn sample_tree() -> (PathBuf, Tree) {
        let path = temp_base();
        create_database(&path, None).expect("create base");
        Connection::open(&path)
            .expect("open")
            .execute_batch(
                "INSERT INTO persons (id, full_name) VALUES
                   (1, 'Anne ANCIENNE'), (2, 'Luc RÉCENT'), (3, 'Sam SANS DATE');
                 INSERT INTO events (id, person_id, kind, date, place) VALUES
                   (10, 1, 'naissance', '25 NOV 1731', 'Bourg, France'),
                   (11, 1, 'décès', '15 OCT 1814', 'Bourg, France'),
                   (12, 2, 'naissance', '1950', NULL);",
            )
            .expect("sample");
        let tree = Tree::load(&path).expect("load tree");
        (path, tree)
    }

    #[test]
    fn default_gate_uses_the_filae_rule() {
        let (path, tree) = sample_tree();
        let gate = DefaultPrivacyGate;
        // Dead in 1814: may leave the base.
        assert!(gate.may_send(&tree, 1));
        // Born in 1950: stays home.
        assert!(!gate.may_send(&tree, 2));
        // Undated and without death: prudently kept home.
        assert!(!gate.may_send(&tree, 3));
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn default_sink_writes_a_research_log_line() {
        let path = temp_base();
        create_database(&path, None).expect("create base");
        let sink = DefaultProofSink;
        sink.log_change(
            &path,
            Site::Filae,
            &Exchange {
                direction: Direction::ToBase,
                person: 7,
                kind: "naissance".to_string(),
                before: "rien".to_string(),
                after: "1750, Volmunster".to_string(),
            },
        )
        .expect("log");
        sink.log_change(
            &path,
            Site::Geneanet,
            &Exchange {
                direction: Direction::ToSite,
                person: 7,
                kind: "décès".to_string(),
                before: "1810".to_string(),
                after: "1812".to_string(),
            },
        )
        .expect("log");

        let connection =
            Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).expect("open");
        let mut statement = connection
            .prepare(
                "SELECT base, query, result FROM research_log
                 WHERE base IN ('Filae', 'Geneanet') ORDER BY id",
            )
            .expect("prepare");
        let rows: Vec<(String, String, String)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows");
        assert_eq!(
            rows,
            vec![
                (
                    "Filae".to_string(),
                    "n° 7, naissance".to_string(),
                    "Filae → base : rien devient 1750, Volmunster".to_string()
                ),
                (
                    "Geneanet".to_string(),
                    "n° 7, décès".to_string(),
                    "base → Geneanet : 1810 devient 1812".to_string()
                ),
            ]
        );
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn seams_default_to_the_application_rules() {
        let (path, tree) = sample_tree();
        let seams = Seams::default();
        assert!(seams.privacy.may_send(&tree, 1));
        assert!(!seams.privacy.may_send(&tree, 2));
        std::fs::remove_file(&path).ok();
    }
}
