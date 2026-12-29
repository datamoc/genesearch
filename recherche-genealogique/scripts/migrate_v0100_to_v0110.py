#!/usr/bin/env python3
"""Migrate an investigation database from schema v0.10.0 to v0.11.0.

Adds the Phase 3 tables (places) and columns (date_original, date_semantic,
place_id on events).

Usage: python migrate_v0100_to_v0110.py <base.db> [--essai]

--essai rolls back everything at the end (dry run).
Stdlib only.
"""
import sqlite3
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import i18n  # noqa: E402
from i18n import tr  # noqa: E402
from schema_utils import column_exists  # noqa: E402
from migration_utils import MigrationError, preflight  # noqa: E402

SOURCE_VERSION = "0.10.0"
TARGET_VERSION = "0.11.0"
REQUIRED_COLUMNS = {"events": {"id", "date", "place"}}
FORBIDDEN_OBJECTS = ("places",)

NEW_TABLES = [
    """CREATE TABLE IF NOT EXISTS places (
  id              INTEGER PRIMARY KEY,
  name            TEXT NOT NULL,
  historical_names TEXT,
  latitude        REAL,
  longitude       REAL,
  precision       TEXT,
  parent_place_id INTEGER REFERENCES places(id),
  notes           TEXT
)""",
    "CREATE INDEX IF NOT EXISTS idx_places_name ON places(name)",
    "CREATE INDEX IF NOT EXISTS idx_places_parent ON places(parent_place_id)",
]

NEW_COLUMNS = [
    ("date_original", "TEXT", None),
    ("date_semantic", "TEXT", None),
    ("place_id", "INTEGER REFERENCES places(id)", None),
]


def migrate(conn):
    preflight(conn, SOURCE_VERSION, TARGET_VERSION, REQUIRED_COLUMNS,
              FORBIDDEN_OBJECTS)
    stats = {"tables_created": 0, "columns_added": 0, "columns_skipped": 0}
    conn.execute("BEGIN")

    for stmt in NEW_TABLES:
        conn.execute(stmt)
        stats["tables_created"] += 1

    for col_name, col_type, col_default in NEW_COLUMNS:
        if column_exists(conn, "events", col_name):
            stats["columns_skipped"] += 1
            continue
        default_clause = f" DEFAULT {col_default}" if col_default else ""
        conn.execute(
            f"ALTER TABLE events ADD COLUMN {col_name} {col_type}{default_clause}"
        )
        stats["columns_added"] += 1

    conn.execute("INSERT OR IGNORE INTO schema_version (version) VALUES ('0.11.0')")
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
            print(tr("migrate3.dry_run", **stats))
        else:
            conn.commit()
            print(tr("migrate3.done", db=db_path, **stats))
        return 0
    except MigrationError as error:
        conn.rollback()
        print(tr("migrate3.error", error=tr(error.key, **error.values)),
              file=sys.stderr)
        return 1
    except sqlite3.Error as error:
        conn.rollback()
        print(tr("migrate3.error", error=str(error)), file=sys.stderr)
        return 1
    finally:
        conn.close()


if __name__ == "__main__":
    sys.exit(main())
