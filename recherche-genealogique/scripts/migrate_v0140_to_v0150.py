#!/usr/bin/env python3
"""Migrate a genesearch v0.14.0 database to v0.15.0 (places, shared stories).

Usage: python migrate_v0140_to_v0150.py <base.db> [--essai] [--backup COPIE.db]

Additive: only new tables, indexes and views are created (schema_v0150.sql);
existing rows are never changed. A timestamped SQLite backup is made before a
real migration. --essai runs everything, then rolls back. Stdlib only.
"""
import sqlite3
import sys
from datetime import datetime
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import i18n  # noqa: E402
from i18n import tr  # noqa: E402
from migration_utils import MigrationError, object_types, preflight, schema_versions  # noqa: E402
from schema_utils import execute_script  # noqa: E402

SOURCE_VERSION = "0.14.0"
TARGET_VERSION = "0.15.0"
SCHEMA_PATH = Path(__file__).with_name("schema_v0150.sql")

REQUIRED_COLUMNS = {
    "persons": {"id", "full_name"},
    "events": {"id", "person_id", "kind", "date", "details", "place_id", "published"},
    "event_date_bounds": {"event_id", "date_min", "date_max"},
    "places": {"id", "name", "parent_place_id", "published"},
    "media": {"id"},
    "sources": {"id"},
    "readings": {"id", "source_id"},
}
NEW_OBJECTS = (
    "place_kinds", "story_kinds", "place_roles", "place_details", "stories",
    "story_people", "story_places", "story_events", "person_places",
    "media_places", "media_stories", "chronicle_evidence",
    "chronique_lieux", "chronique_personnes",
)


def create_backup(db_path, requested):
    """Copy the database through a separate read connection."""
    stamp = datetime.now().strftime("%Y%m%d-%H%M%S")
    path = Path(requested) if requested else db_path.with_name(
        f"{db_path.name}.avant-v0150-{stamp}.bak")
    if path.exists():
        raise MigrationError("migrate7.backup_exists", path=str(path))
    source, destination = sqlite3.connect(str(db_path)), sqlite3.connect(str(path))
    try:
        source.backup(destination)
    finally:
        destination.close()
        source.close()
    return path


def parse_args(args):
    """Return (database, dry run, backup path), or None when the usage is wrong."""
    args = list(args)
    dry_run = "--essai" in args
    if dry_run:
        args.remove("--essai")
    backup = None
    if "--backup" in args:
        index = args.index("--backup")
        if index + 1 >= len(args):
            return None
        backup = args[index + 1]
        del args[index:index + 2]
    if len(args) != 1 or args[0].startswith("-"):
        return None
    return Path(args[0]), dry_run, backup


def main():
    args = i18n.init(sys.argv[1:])
    if "-h" in args or "--help" in args:
        print(tr("migrate7.usage"))
        return 0
    parsed = parse_args(args)
    if parsed is None:
        print(tr("migrate7.usage"), file=sys.stderr)
        return 2
    db_path, dry_run, backup_arg = parsed
    if not db_path.is_file():
        print(tr("migrate7.not_found", db=str(db_path)), file=sys.stderr)
        return 2

    conn = sqlite3.connect(str(db_path), isolation_level=None)
    backup_path = None
    try:
        conn.execute("PRAGMA foreign_keys = ON")
        conn.execute("PRAGMA busy_timeout = 5000")
        # Lock out other writers before checking and copying the database.
        conn.execute("BEGIN IMMEDIATE")
        versions = schema_versions(conn, object_types(conn))
        if TARGET_VERSION in versions:
            conn.rollback()
            print(tr("migrate7.already", db=str(db_path)))
            return 0
        preflight(conn, SOURCE_VERSION, TARGET_VERSION, REQUIRED_COLUMNS, NEW_OBJECTS)
        if not dry_run:
            backup_path = create_backup(db_path, backup_arg)
        execute_script(conn, SCHEMA_PATH.read_text(encoding="utf-8"))
        if dry_run:
            conn.rollback()
            print(tr("migrate7.dry_run", n=len(NEW_OBJECTS)))
        else:
            conn.commit()
            print(tr("migrate7.done", db=str(db_path), backup=str(backup_path),
                     n=len(NEW_OBJECTS)))
        return 0
    except (MigrationError, sqlite3.Error, OSError) as error:
        if conn.in_transaction:
            conn.rollback()
        text = tr(error.key, **error.values) if isinstance(error, MigrationError) else str(error)
        print(tr("migrate7.error", error=text), file=sys.stderr)
        if backup_path:
            print(tr("migrate7.backup_kept", path=str(backup_path)), file=sys.stderr)
        return 1
    finally:
        conn.close()


if __name__ == "__main__":
    sys.exit(main())
