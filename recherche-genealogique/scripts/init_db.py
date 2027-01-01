#!/usr/bin/env python3
"""Create (or complete) the SQLite database of a genealogy investigation.

Usage: python init_db.py investigation.db
Standard library only.
"""
import sqlite3
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import i18n  # noqa: E402
from i18n import tr  # noqa: E402
from schema_utils import apply_optional_fts, execute_script, rebuild_fts  # noqa: E402


def main() -> int:
    args = i18n.init(sys.argv[1:])
    if args and args[0] in ("-h", "--help"):
        print(tr("init.usage"))
        return 0
    if len(args) != 1:
        print(tr("init.usage"), file=sys.stderr)
        return 2
    db_path = Path(args[0])
    schema_dir = Path(__file__).parent
    schema = (schema_dir / "schema.sql").read_text(encoding="utf-8")
    fts_path = schema_dir / "schema_fts_v0140.sql"
    fts_status = "skipped"
    with sqlite3.connect(db_path) as conn:
        conn.execute("PRAGMA foreign_keys = ON")
        execute_script(conn, schema)
        execute_script(conn, (schema_dir / "schema_v0150.sql").read_text(encoding="utf-8"))
        if fts_path.exists():
            fts_status = apply_optional_fts(
                conn, fts_path.read_text(encoding="utf-8"))
            if fts_status == "ok":
                rebuild_fts(conn)
        tables = [r[0] for r in conn.execute(
            "SELECT name FROM sqlite_master WHERE type='table' "
            "AND name NOT LIKE 'recherche_fts_%' ORDER BY name")]
    if fts_status == "unavailable":
        print(tr("init.fts_unavailable"), file=sys.stderr)
    print(tr("init.ready", db=db_path, n=len(tables), names=", ".join(tables)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
