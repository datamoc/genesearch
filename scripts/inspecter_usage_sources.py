"""Lister l’usage de sources cibles en lecture seule.

Usage : PYTHONIOENCODING=utf-8 python inspecter_usage_sources.py arbre.db ID [ID ...]
"""
import json
import sqlite3
import sys
from pathlib import Path


def main():
    if len(sys.argv) < 3:
        raise SystemExit("usage: python inspecter_usage_sources.py arbre.db ID [ID ...]")
    path = Path(sys.argv[1]).resolve()
    source_ids = [int(value) for value in sys.argv[2:]]
    connection = sqlite3.connect(f"file:{path.as_posix()}?mode=ro", uri=True)
    connection.row_factory = sqlite3.Row
    try:
        connection.execute("PRAGMA query_only=ON")
        connection.execute("BEGIN")
        marks = ",".join("?" for _ in source_ids)
        sources = [dict(row) for row in connection.execute(
            f"SELECT * FROM sources WHERE id IN ({marks}) ORDER BY id", source_ids)]
        evidence = [dict(row) for row in connection.execute(
            f"""SELECT id, claim, certainty, event_id, relation_id, source_id
                FROM evidence WHERE source_id IN ({marks}) ORDER BY id""", source_ids)]
        print(json.dumps({"db": str(path), "sources": sources, "evidence": evidence},
                         ensure_ascii=False, indent=2))
        connection.rollback()
    finally:
        connection.close()


if __name__ == "__main__":
    main()
