#!/usr/bin/env python3
"""Migrate an investigation database from schema v0.12.0 to v0.13.0.

Adds the `published` column to persons, sources, events, relations, places, media.

Usage: python migrate_v0120_to_v0130.py <base.db> [--essai]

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

SOURCE_VERSION = "0.12.0"
TARGET_VERSION = "0.13.0"

TABLES_TO_ALTER = ["persons", "sources", "events", "relations", "places", "media"]


def table_exists(conn, table):
    row = conn.execute(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?", (table,)
    ).fetchone()
    return row is not None


def migrate(conn):
    preflight(conn, SOURCE_VERSION, TARGET_VERSION)
    stats = {"columns_added": 0, "columns_skipped": 0, "tables_skipped": 0}
    conn.execute("BEGIN")

    for table in TABLES_TO_ALTER:
        if not table_exists(conn, table):
            stats["tables_skipped"] += 1
            continue
        if column_exists(conn, table, "published"):
            stats["columns_skipped"] += 1
            continue
        conn.execute(
            f"ALTER TABLE {table} ADD COLUMN published INTEGER NOT NULL DEFAULT 0"
        )
        stats["columns_added"] += 1

    conn.execute("INSERT OR IGNORE INTO schema_version (version) VALUES ('0.13.0')")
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
            print(tr("migrate5.dry_run", **stats))
        else:
            conn.commit()
            print(tr("migrate5.done", db=db_path, **stats))
        return 0
    except MigrationError as error:
        conn.rollback()
        print(tr("migrate5.error", error=tr(error.key, **error.values)),
              file=sys.stderr)
        return 1
    except sqlite3.Error as error:
        conn.rollback()
        print(tr("migrate5.error", error=str(error)), file=sys.stderr)
        return 1
    finally:
        conn.close()


if __name__ == "__main__":
    sys.exit(main())
