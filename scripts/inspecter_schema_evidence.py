"""Inspecter le schéma evidence/relations en lecture seule, sans écrire dans la base.

Usage : PYTHONIOENCODING=utf-8 python inspecter_schema_evidence.py arbre.db
"""
import json
import sqlite3
import sys
from pathlib import Path


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: python inspecter_schema_evidence.py arbre.db")
    path = Path(sys.argv[1]).resolve()
    connection = sqlite3.connect(f"file:{path.as_posix()}?mode=ro", uri=True)
    try:
        connection.execute("PRAGMA query_only=ON")
        connection.execute("BEGIN")
        schema = [row[0] for row in connection.execute(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name IN ('evidence','relations','research_log') ORDER BY name"
        )]
        counts = {
            "evidence_unlinked": connection.execute(
                "SELECT COUNT(*) FROM evidence WHERE event_id IS NULL AND relation_id IS NULL"
            ).fetchone()[0],
            "evidence_both_linked": connection.execute(
                "SELECT COUNT(*) FROM evidence WHERE event_id IS NOT NULL AND relation_id IS NOT NULL"
            ).fetchone()[0],
            "max_evidence_id": connection.execute("SELECT MAX(id) FROM evidence").fetchone()[0],
            "max_research_log_id": connection.execute("SELECT MAX(id) FROM research_log").fetchone()[0],
        }
        print(json.dumps({"schema": schema, "counts": counts}, ensure_ascii=False, indent=2))
        connection.rollback()
    finally:
        connection.close()


if __name__ == "__main__":
    main()
