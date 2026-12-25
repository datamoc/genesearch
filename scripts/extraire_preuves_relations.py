#!/usr/bin/env python3
"""Liste en lecture seule toutes les preuves de relations données.

Usage : python scripts/extraire_preuves_relations.py BASE.db ID_RELATION [...]
La sortie locale peut contenir des données familiales sensibles.
"""
from __future__ import annotations

import json
import sqlite3
import sys
from pathlib import Path


def dicts(cursor: sqlite3.Cursor) -> list[dict]:
    return [dict(row) for row in cursor.fetchall()]


def main() -> int:
    if len(sys.argv) < 3:
        print(__doc__, file=sys.stderr)
        return 2
    db = Path(sys.argv[1]).resolve()
    relation_ids = [int(value) for value in sys.argv[2:]]
    connection = sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)
    connection.row_factory = sqlite3.Row
    try:
        connection.execute("BEGIN")
        marks = ",".join("?" for _ in relation_ids)
        evidence = dicts(connection.execute(
            f"""SELECT e.*, s.label AS source_label, s.reference AS source_reference,
                       s.local_file AS source_local_file, s.url AS source_url
                FROM evidence e LEFT JOIN sources s ON s.id=e.source_id
                WHERE e.relation_id IN ({marks}) ORDER BY e.relation_id, e.id""",
            relation_ids,
        ))
        relations = dicts(connection.execute(
            f"SELECT * FROM relations WHERE id IN ({marks}) ORDER BY id", relation_ids
        ))
        print(json.dumps({
            "db": str(db),
            "relations": relations,
            "evidence": evidence,
        }, ensure_ascii=False, indent=2))
        return 0
    finally:
        connection.close()


if __name__ == "__main__":
    raise SystemExit(main())
