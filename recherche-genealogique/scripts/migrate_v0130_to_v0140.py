#!/usr/bin/env python3
"""Migrate a genesearch v0.13.0 database to the hybrid v0.14.0 schema.

Usage: python migrate_v0130_to_v0140.py <base.db> [--essai] [--sans-fts]
       [--fts-only] [--backup COPIE.db]

The migration is additive: existing tables, IDs, evidence and research logs are
preserved. A timestamped SQLite backup is created before a real migration.
--essai rolls back all DDL and data changes and creates no backup. --sans-fts
skips the optional FTS5 index. --fts-only installs or rebuilds FTS5 on an
existing v0.14.0 database. FTS5 unavailability is reported without preventing
the core migration.

Stdlib only. Do not run this against a database older than v0.13.0: apply the
previous migrations first.
"""
import calendar
import re
import sqlite3
import sys
from datetime import date, datetime, timedelta
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import i18n  # noqa: E402
from i18n import tr  # noqa: E402
from schema_utils import apply_optional_fts, execute_script, rebuild_fts  # noqa: E402
from semantic_dates import parse_semantic_date  # noqa: E402
from migration_utils import VERSION_ORDER  # noqa: E402

SOURCE_VERSION = "0.13.0"
TARGET_VERSION = "0.14.0"
SCHEMA_PATH = Path(__file__).with_name("schema.sql")
FTS_PATH = Path(__file__).with_name("schema_fts_v0140.sql")

REQUIRED_COLUMNS = {
    "persons": {"id", "full_name", "published"},
    "sources": {"id", "label", "published"},
    "events": {"id", "person_id", "kind", "date", "place", "date_original",
               "date_semantic", "place_id", "published"},
    "relations": {"id", "person_a", "person_b", "kind", "published"},
    "places": {"id", "name", "published"},
    "media": {"id", "filename", "sha256", "published"},
    "readings": {"id", "source_id", "locator_type", "locator_value",
                 "transcription", "translation", "observation", "read_at"},
    "claims": {"id", "subject_type", "subject_id"},
    "claim_readings": {"claim_id", "reading_id"},
}

NEW_OBJECTS = {
    "event_date_bounds": "table",
    "union_details": "table",
    "parentage_details": "table",
    "citation_details": "table",
    "reading_targets": "table",
    "suggestions_ia": "table",
    "personnes": "view",
    "unions": "view",
    "union_conjoints": "view",
    "union_parent_links": "view",
    "union_enfants": "view",
    "citations": "view",
    "liens_citations": "view",
}


class MigrationError(Exception):
    """The database cannot be migrated safely."""


def object_type(conn, name):
    row = conn.execute(
        "SELECT type FROM sqlite_master WHERE name = ?", (name,)
    ).fetchone()
    return row[0] if row else None


def preflight(conn, fts_only=False):
    """Validate the source, or the hybrid objects when only repairing FTS."""
    tables = {row[0] for row in conn.execute(
        "SELECT name FROM sqlite_master WHERE type = 'table'")}
    missing_tables = sorted(set(REQUIRED_COLUMNS) - tables)
    if "schema_version" not in tables:
        missing_tables.append("schema_version")
    if missing_tables:
        raise MigrationError(tr("migrate6.missing_tables",
                                tables=", ".join(sorted(set(missing_tables)))))

    for table, required in REQUIRED_COLUMNS.items():
        columns = {row[1] for row in conn.execute(f"PRAGMA table_info({table})")}
        missing = sorted(required - columns)
        if missing:
            raise MigrationError(tr("migrate6.missing_columns",
                                    table=table, columns=", ".join(missing)))

    versions = {row[0] for row in conn.execute("SELECT version FROM schema_version")}
    unknown = sorted(versions - set(VERSION_ORDER))
    if unknown:
        expected = TARGET_VERSION if fts_only else SOURCE_VERSION
        raise MigrationError(tr("migrate6.bad_version", expected=expected,
                                found=", ".join(sorted(versions)) or "aucune"))
    conflicts = []
    for name, expected in NEW_OBJECTS.items():
        actual = object_type(conn, name)
        if actual and actual != expected:
            conflicts.append(f"{name} ({actual} ≠ {expected})")
    if conflicts:
        raise MigrationError(tr("migrate6.conflicts", objects=", ".join(conflicts)))

    fts_type = object_type(conn, "recherche_fts")
    if fts_type:
        sql = conn.execute(
            "SELECT sql FROM sqlite_master WHERE name = 'recherche_fts'"
        ).fetchone()[0] or ""
        if "fts5" not in sql.lower():
            raise MigrationError(tr("migrate6.conflicts",
                                    objects="recherche_fts (table ordinaire ≠ FTS5)"))

    if TARGET_VERSION in versions:
        if fts_only:
            invalid = []
            for name, expected in NEW_OBJECTS.items():
                actual = object_type(conn, name)
                if actual != expected:
                    invalid.append(f"{name} ({actual or 'absent'} != {expected})")
            if invalid:
                raise MigrationError(tr("migrate6.conflicts",
                                        objects=", ".join(invalid)))
        return True
    if fts_only:
        raise MigrationError(tr("migrate6.bad_version",
                                expected=TARGET_VERSION,
                                found=", ".join(sorted(versions)) or "aucune"))
    if SOURCE_VERSION not in versions:
        raise MigrationError(tr("migrate6.bad_version",
                                expected=SOURCE_VERSION,
                                found=", ".join(sorted(versions)) or "aucune"))
    return False


def _iso_bounds(value):
    """Return inclusive ISO bounds only for an unambiguous ISO date."""
    if not value:
        return None
    value = value.strip()
    if re.fullmatch(r"\d{4}", value):
        year = int(value)
        try:
            first = date(year, 1, 1)
            last = date(year, 12, 31)
        except ValueError:
            return None
        return first.isoformat(), last.isoformat()
    if re.fullmatch(r"\d{4}-\d{2}", value):
        year, month = (int(part) for part in value.split("-"))
        try:
            last_day = calendar.monthrange(year, month)[1]
            date(year, month, 1)
        except (ValueError, IndexError):
            return None
        return f"{year:04d}-{month:02d}-01", f"{year:04d}-{month:02d}-{last_day:02d}"
    if re.fullmatch(r"\d{4}-\d{2}-\d{2}", value):
        try:
            date.fromisoformat(value)
        except ValueError:
            return None
        return value, value
    return None


def derived_bounds(date_value, semantic_value):
    """Derive search bounds without changing the original date text.

    Approximate « about » values are deliberately not converted to an arbitrary
    ±2-year interval. Explicit bounds and exact ISO dates are safe to normalize.
    """
    parsed = parse_semantic_date(semantic_value) if semantic_value else None
    if parsed:
        kind = parsed["type"]
        if kind == "exact":
            bounds = _iso_bounds(parsed.get("value"))
            return bounds + ("derivee_date_semantic",) if bounds else None
        if kind in ("before", "after"):
            bounds = _iso_bounds(parsed.get("value"))
            if not bounds:
                return None
            try:
                if kind == "before":
                    # Exclude the whole referenced day/month/year: use the day
                    # before its first day, not the last day of that period.
                    boundary = date.fromisoformat(bounds[0]) - timedelta(days=1)
                    return None, boundary.isoformat(), "derivee_date_semantic"
                # Symmetrically, « after » starts on the day after the last
                # day of the referenced day/month/year.
                boundary = date.fromisoformat(bounds[1]) + timedelta(days=1)
                return boundary.isoformat(), None, "derivee_date_semantic"
            except (ValueError, OverflowError):
                return None
        if kind in ("between", "period"):
            first = _iso_bounds(parsed["from"])
            last = _iso_bounds(parsed["to"])
            if first and last:
                return first[0], last[1], "derivee_date_semantic"
            return None
        if kind == "alternatives":
            bounds = [_iso_bounds(value) for value in parsed["values"]]
            bounds = [bound for bound in bounds if bound]
            if bounds:
                return (min(bound[0] for bound in bounds),
                        max(bound[1] for bound in bounds),
                        "derivee_date_semantic")
            return None
        return None  # about and unknown forms stay unbounded
    bounds = _iso_bounds(date_value)
    return bounds + ("derivee_date_iso",) if bounds else None


def _changes(conn, before):
    return conn.total_changes - before


def backfill(conn):
    """Populate extension tables without replacing any existing user data."""
    stats = {}

    before = conn.total_changes
    conn.execute("""
        INSERT OR IGNORE INTO union_details(relation_id, type_union)
        SELECT r.id,
               CASE WHEN r.kind IN ('époux', 'mariage') THEN 'mariage' ELSE 'autre' END
        FROM relations r
        WHERE r.kind IN ('époux', 'union', 'mariage')
          AND EXISTS (SELECT 1 FROM persons p WHERE p.id = r.person_a)
          AND EXISTS (SELECT 1 FROM persons p WHERE p.id = r.person_b)
    """)
    stats["unions"] = _changes(conn, before)

    before = conn.total_changes
    conn.execute("""
        INSERT OR IGNORE INTO parentage_details(relation_id, lien_type)
        SELECT r.id, 'inconnu'
        FROM relations r
        WHERE r.kind = 'parent'
          AND EXISTS (SELECT 1 FROM persons p WHERE p.id = r.person_a)
          AND EXISTS (SELECT 1 FROM persons p WHERE p.id = r.person_b)
    """)
    stats["parentage_links"] = _changes(conn, before)

    before = conn.total_changes
    conn.execute("""
        INSERT OR IGNORE INTO citation_details(reading_id, qualite)
        SELECT r.id, 'inconnue'
        FROM readings r
        WHERE EXISTS (SELECT 1 FROM sources s WHERE s.id = r.source_id)
    """)
    stats["citation_details"] = _changes(conn, before)

    before = conn.total_changes
    rows = conn.execute(
        "SELECT id, date, date_semantic FROM events ORDER BY id"
    ).fetchall()
    for event_id, date_value, semantic_value in rows:
        bounds = derived_bounds(date_value, semantic_value)
        if not bounds:
            continue
        date_min, date_max, basis = bounds
        conn.execute("""
            INSERT OR IGNORE INTO event_date_bounds(
                event_id, date_min, date_max, bound_basis)
            VALUES (?, ?, ?, ?)
        """, (event_id, date_min, date_max, basis))
    stats["date_bounds"] = _changes(conn, before)

    before = conn.total_changes
    target_specs = (
        ("person", "person_id", "person", "persons"),
        ("event", "event_id", "event", "events"),
        ("relation", "relation_id", "relation", "relations"),
    )
    for subject_type, column, prefix, target_table in target_specs:
        conn.execute(f"""
            INSERT OR IGNORE INTO reading_targets(
                reading_id, target_key, {column}, field_name)
            SELECT cr.reading_id, '{prefix}:' || c.subject_id, c.subject_id, ''
            FROM claim_readings cr
            JOIN claims c ON c.id = cr.claim_id
            WHERE c.subject_type = ?
              AND EXISTS (SELECT 1 FROM {target_table} t WHERE t.id = c.subject_id)
        """, (subject_type,))
    stats["reading_targets"] = _changes(conn, before)
    return stats


def repair_fts(conn, fts_text):
    """Install or refresh FTS objects, then rebuild all indexed rows."""
    status = apply_optional_fts(conn, fts_text)
    if status == "ok":
        rebuild_fts(conn)
    return status


def apply_migration(conn, schema_text, fts_text, skip_fts=False):
    execute_script(conn, schema_text)
    stats = backfill(conn)
    if skip_fts:
        stats["fts"] = "skipped"
    else:
        stats["fts"] = repair_fts(conn, fts_text)
    conn.execute(
        "INSERT OR IGNORE INTO schema_version(version) VALUES (?)",
        (TARGET_VERSION,),
    )
    return stats


def create_backup(db_path, requested_path=None):
    if requested_path:
        backup_path = Path(requested_path)
    else:
        stamp = datetime.now().strftime("%Y%m%d-%H%M%S")
        backup_path = db_path.with_name(
            f"{db_path.name}.avant-v0140-{stamp}.bak")
    if backup_path.exists():
        raise MigrationError(tr("migrate6.backup_exists", path=str(backup_path)))
    backup_path.parent.mkdir(parents=True, exist_ok=True)
    # Use a separate read connection: the migration connection holds
    # BEGIN IMMEDIATE, and Connection.backup() would wait on itself.
    source = sqlite3.connect(str(db_path))
    destination = sqlite3.connect(str(backup_path))
    try:
        source.backup(destination)
    finally:
        destination.close()
        source.close()
    return backup_path


def parse_args(argv):
    args = i18n.init(argv)
    dry_run = "--essai" in args
    skip_fts = "--sans-fts" in args
    fts_only = "--fts-only" in args
    if skip_fts and fts_only:
        raise MigrationError(tr("migrate6.fts_only_conflict"))
    backup = None
    positional = []
    i = 0
    while i < len(args):
        arg = args[i]
        if arg in ("--essai", "--sans-fts", "--fts-only"):
            i += 1
        elif arg == "--backup" and i + 1 < len(args):
            backup = args[i + 1]
            i += 2
        elif arg.startswith("--"):
            raise MigrationError(tr("migrate6.bad_option", option=arg))
        else:
            positional.append(arg)
            i += 1
    if len(positional) != 1:
        raise MigrationError(tr("migrate6.usage"))
    return Path(positional[0]), dry_run, skip_fts, fts_only, backup


def main():
    argv = sys.argv[1:]
    if "-h" in argv or "--help" in argv:
        i18n.init(argv)
        print(tr("migrate6.usage"))
        return 0
    try:
        db_path, dry_run, skip_fts, fts_only, backup_arg = parse_args(argv)
    except MigrationError as error:
        print(str(error), file=sys.stderr)
        print(__doc__, file=sys.stderr)
        return 2
    if not db_path.is_file():
        print(tr("migrate6.not_found", db=str(db_path)), file=sys.stderr)
        return 2

    conn = sqlite3.connect(str(db_path))
    conn.execute("PRAGMA foreign_keys = ON")
    conn.execute("PRAGMA busy_timeout = 5000")
    backup_path = None
    try:
        target_installed = preflight(conn, fts_only=fts_only)
        if target_installed and not fts_only:
            print(tr("migrate6.already", db=str(db_path)))
            return 0
        schema_text = "" if fts_only else SCHEMA_PATH.read_text(encoding="utf-8")
        fts_text = FTS_PATH.read_text(encoding="utf-8") if FTS_PATH.exists() else ""
        # Lock out other writers first. The backup uses a separate read
        # connection, so it sees the locked pre-change state without waiting
        # on the migration connection itself.
        conn.execute("BEGIN IMMEDIATE")
        if not dry_run:
            backup_path = create_backup(db_path, backup_arg)
        if fts_only:
            stats = {"fts": repair_fts(conn, fts_text)}
        else:
            stats = apply_migration(conn, schema_text, fts_text, skip_fts)
        if dry_run:
            conn.rollback()
            if fts_only:
                print(tr("migrate6.fts_dry_run", **stats))
            else:
                print(tr("migrate6.dry_run", **stats))
        else:
            conn.commit()
            if fts_only:
                print(tr("migrate6.fts_done", db=str(db_path),
                         backup=str(backup_path), **stats))
            else:
                print(tr("migrate6.done", db=str(db_path), backup=str(backup_path),
                         **stats))
        if stats["fts"] == "unavailable":
            print(tr("migrate6.fts_unavailable"), file=sys.stderr)
        return 0
    except (MigrationError, sqlite3.Error, OSError) as error:
        conn.rollback()
        print(tr("migrate6.error", error=str(error)), file=sys.stderr)
        if backup_path:
            print(tr("migrate6.backup_kept", path=str(backup_path)), file=sys.stderr)
        return 1
    finally:
        conn.close()


if __name__ == "__main__":
    sys.exit(main())
