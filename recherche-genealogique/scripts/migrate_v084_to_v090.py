#!/usr/bin/env python3
"""Migrate an investigation database from schema v0.8.x to v0.9.0.

Adds the Phase 1 tables (readings, claims, claim_readings, schema_version)
and converts existing `evidence` rows into `claims` + `readings`.

Usage: python migrate_v084_to_v090.py <base.db> [--essai]

The original `evidence` table is kept untouched for backward compatibility.
--essai rolls back everything at the end (dry run).
Stdlib only.
"""
import sqlite3
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import i18n  # noqa: E402
from i18n import tr  # noqa: E402
from migration_utils import MigrationError, preflight  # noqa: E402

SOURCE_VERSION = None  # v0.8.x, sans table schema_version
TARGET_VERSION = "0.9.0"
REQUIRED_COLUMNS = {
    "persons": {"id", "full_name"},
    "sources": {"id", "label"},
    "events": {"id", "person_id", "kind", "date", "place", "details"},
    "relations": {"id", "person_a", "person_b", "kind"},
    "evidence": {"id", "claim", "event_id", "relation_id", "source_id",
                 "certainty", "reader", "notes"},
    "research_log": {"id", "searched_on", "base", "query", "period",
                     "result", "next_step"},
}
FORBIDDEN_OBJECTS = ("readings", "claims", "claim_readings")

NEW_SCHEMA_STATEMENTS = [
    """CREATE TABLE IF NOT EXISTS schema_version (
  version     TEXT PRIMARY KEY,
  applied_at  TEXT NOT NULL DEFAULT (datetime('now'))
)""",
    """CREATE TABLE IF NOT EXISTS readings (
  id              INTEGER PRIMARY KEY,
  source_id       INTEGER NOT NULL REFERENCES sources(id),
  locator_type    TEXT,
  locator_value   TEXT,
  region          TEXT,
  transcription   TEXT,
  translation     TEXT,
  observation     TEXT,
  reader          TEXT,
  read_at         TEXT DEFAULT (datetime('now')),
  supersedes      INTEGER REFERENCES readings(id)
)""",
    """CREATE TABLE IF NOT EXISTS claims (
  id              INTEGER PRIMARY KEY,
  subject_type    TEXT NOT NULL CHECK (subject_type IN ('person','event','relation')),
  subject_id      INTEGER NOT NULL,
  proposition     TEXT NOT NULL,
  status          TEXT NOT NULL DEFAULT 'proposed'
                  CHECK (status IN ('proposed','supported','disputed','rejected')),
  certainty       TEXT CHECK (certainty IN ('A','B','C')),
  created_by      TEXT,
  created_at      TEXT DEFAULT (datetime('now')),
  supersedes      INTEGER REFERENCES claims(id),
  notes           TEXT
)""",
    """CREATE TABLE IF NOT EXISTS claim_readings (
  id              INTEGER PRIMARY KEY,
  claim_id        INTEGER NOT NULL REFERENCES claims(id),
  reading_id      INTEGER NOT NULL REFERENCES readings(id),
  stance          TEXT NOT NULL DEFAULT 'supports'
                  CHECK (stance IN ('supports','contradicts','neutral')),
  note            TEXT,
  UNIQUE (claim_id, reading_id)
)""",
    "CREATE INDEX IF NOT EXISTS idx_readings_source ON readings(source_id)",
    "CREATE INDEX IF NOT EXISTS idx_claims_subject ON claims(subject_type, subject_id)",
    "CREATE INDEX IF NOT EXISTS idx_claims_status ON claims(status)",
    "CREATE INDEX IF NOT EXISTS idx_claim_readings_claim ON claim_readings(claim_id)",
    "CREATE INDEX IF NOT EXISTS idx_claim_readings_reading ON claim_readings(reading_id)",
]


def table_exists(conn, name):
    row = conn.execute(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?", (name,)
    ).fetchone()
    return row is not None


def migrate(conn):
    """Apply the v0.9.0 schema and convert evidence rows. Returns stats."""
    preflight(conn, SOURCE_VERSION, TARGET_VERSION, REQUIRED_COLUMNS,
              FORBIDDEN_OBJECTS)
    stats = {"readings": 0, "claims": 0, "claim_readings": 0, "skipped": 0}

    # Begin explicit transaction so DDL can be rolled back on dry-run
    conn.execute("BEGIN")

    # 1. Create new tables (one statement at a time so dry-run rollback works)
    for stmt in NEW_SCHEMA_STATEMENTS:
        conn.execute(stmt)

    # 2. Check if evidence table exists and has data
    if not table_exists(conn, "evidence"):
        conn.execute("INSERT OR IGNORE INTO schema_version (version) VALUES ('0.9.0')")
        return stats

    # 3. Convert each evidence row to claim + reading + claim_reading
    rows = conn.execute(
        "SELECT id, claim, event_id, relation_id, source_id, certainty, reader, notes "
        "FROM evidence ORDER BY id"
    ).fetchall()

    for row in rows:
        ev_id, claim_text, event_id, relation_id, source_id, certainty, reader, notes = row

        if source_id is None:
            stats["skipped"] += 1
            continue

        # Determine subject_type and subject_id
        if event_id is not None:
            subject_type, subject_id = "event", event_id
        elif relation_id is not None:
            subject_type, subject_id = "relation", relation_id
        else:
            subject_type, subject_id = "person", None  # orphan evidence

        # Skip orphan evidence (no target)
        if subject_id is None:
            stats["skipped"] += 1
            continue

        # Determine status from certainty and notes
        status = "supported"
        notes_lower = (notes or "").lower()
        if "réfuté" in notes_lower or "refute" in notes_lower or "corrigé" in notes_lower:
            status = "disputed"
        elif certainty == "C":
            status = "proposed"

        # Create the reading (from evidence notes/transcription)
        cur = conn.execute(
            "INSERT INTO readings (source_id, transcription, observation, reader) "
            "VALUES (?, ?, ?, ?)",
            (source_id, notes, None, reader),
        )
        reading_id = cur.lastrowid
        stats["readings"] += 1

        # Create the claim
        cur = conn.execute(
            "INSERT INTO claims (subject_type, subject_id, proposition, status, certainty, created_by, notes) "
            "VALUES (?, ?, ?, ?, ?, ?, ?)",
            (subject_type, subject_id, claim_text, status, certainty, reader, notes),
        )
        claim_id = cur.lastrowid
        stats["claims"] += 1

        # Link claim to reading
        conn.execute(
            "INSERT INTO claim_readings (claim_id, reading_id, stance) VALUES (?, ?, 'supports')",
            (claim_id, reading_id),
        )
        stats["claim_readings"] += 1

    # 4. Record schema version
    conn.execute("INSERT OR IGNORE INTO schema_version (version) VALUES ('0.9.0')")
    return stats


def main():
    args = i18n.init(sys.argv[1:])
    dry_run = "--essai" in args
    args = [a for a in args if a != "--essai"]
    if len(args) != 1 or not Path(args[0]).is_file():
        print(__doc__, file=sys.stderr)
        return 2

    db_path = args[0]

    conn = sqlite3.connect(db_path)
    conn.execute("PRAGMA foreign_keys = ON")
    try:
        stats = migrate(conn)
        if dry_run:
            conn.rollback()
            print(tr("migrate.dry_run", **stats))
        else:
            conn.commit()
            print(tr("migrate.done", db=db_path, **stats))
        return 0
    except MigrationError as error:
        conn.rollback()
        print(tr("migrate.error", error=tr(error.key, **error.values)),
              file=sys.stderr)
        return 1
    except sqlite3.Error as error:
        conn.rollback()
        print(tr("migrate.error", error=str(error)), file=sys.stderr)
        return 1
    finally:
        conn.close()


if __name__ == "__main__":
    sys.exit(main())
