#!/usr/bin/env python3
"""Migrate an investigation database from schema v0.11.0 to v0.12.0.

Adds the Phase 4 tables (media, media_people, media_events).

Usage: python migrate_v0110_to_v0120.py <base.db> [--essai]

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

SOURCE_VERSION = "0.11.0"
TARGET_VERSION = "0.12.0"
REQUIRED_COLUMNS = {
    "persons": {"id"}, "sources": {"id"}, "events": {"id"},
}
FORBIDDEN_OBJECTS = ("media", "media_people", "media_events")

NEW_TABLES = [
    """CREATE TABLE IF NOT EXISTS media (
  id                  INTEGER PRIMARY KEY,
  source_id           INTEGER REFERENCES sources(id),
  filename            TEXT NOT NULL,
  original_filename   TEXT,
  sha256              TEXT,
  media_type          TEXT NOT NULL DEFAULT 'original'
                      CHECK (media_type IN ('original','derivative','transcription')),
  derived_from_media_id INTEGER REFERENCES media(id),
  derived_page        INTEGER,
  derived_region      TEXT,
  mime_type           TEXT,
  notes               TEXT,
  created_at          TEXT DEFAULT (datetime('now'))
)""",
    """CREATE TABLE IF NOT EXISTS media_people (
  media_id    INTEGER NOT NULL REFERENCES media(id),
  person_id   INTEGER NOT NULL REFERENCES persons(id),
  role        TEXT,
  PRIMARY KEY (media_id, person_id)
)""",
    """CREATE TABLE IF NOT EXISTS media_events (
  media_id    INTEGER NOT NULL REFERENCES media(id),
  event_id    INTEGER NOT NULL REFERENCES events(id),
  PRIMARY KEY (media_id, event_id)
)""",
    "CREATE INDEX IF NOT EXISTS idx_media_source ON media(source_id)",
    "CREATE INDEX IF NOT EXISTS idx_media_sha256 ON media(sha256)",
    "CREATE INDEX IF NOT EXISTS idx_media_derived ON media(derived_from_media_id)",
    "CREATE INDEX IF NOT EXISTS idx_media_people_person ON media_people(person_id)",
    "CREATE INDEX IF NOT EXISTS idx_media_events_event ON media_events(event_id)",
]


def migrate(conn):
    preflight(conn, SOURCE_VERSION, TARGET_VERSION, REQUIRED_COLUMNS,
              FORBIDDEN_OBJECTS)
    stats = {"tables_created": 0}
    conn.execute("BEGIN")
    for stmt in NEW_TABLES:
        conn.execute(stmt)
        stats["tables_created"] += 1
    conn.execute("INSERT OR IGNORE INTO schema_version (version) VALUES ('0.12.0')")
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
            print(tr("migrate4.dry_run", **stats))
        else:
            conn.commit()
            print(tr("migrate4.done", db=db_path, **stats))
        return 0
    except MigrationError as error:
        conn.rollback()
        print(tr("migrate4.error", error=tr(error.key, **error.values)),
              file=sys.stderr)
        return 1
    except sqlite3.Error as error:
        conn.rollback()
        print(tr("migrate4.error", error=str(error)), file=sys.stderr)
        return 1
    finally:
        conn.close()


if __name__ == "__main__":
    sys.exit(main())
