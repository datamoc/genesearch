#!/usr/bin/env python3
"""Extraction locale en lecture seule de preuves et de leurs cibles.

Usage : python scripts/extraire_preuves.py BASE.db ID_PREUVE [ID_PREUVE ...]
N'écrit rien dans la base. La sortie peut contenir des données familiales sensibles.
"""
from __future__ import annotations

import json
import sqlite3
import sys
from pathlib import Path


def rows(cursor: sqlite3.Cursor) -> list[dict]:
    return [dict(row) for row in cursor.fetchall()]


def main() -> int:
    if len(sys.argv) < 3:
        print(__doc__, file=sys.stderr)
        return 2
    db = Path(sys.argv[1]).resolve()
    ids = [int(value) for value in sys.argv[2:]]
    uri = db.as_uri() + "?mode=ro"
    connection = sqlite3.connect(uri, uri=True)
    connection.row_factory = sqlite3.Row
    try:
        connection.execute("BEGIN")
        marks = ",".join("?" for _ in ids)
        evidence = rows(connection.execute(
            f"SELECT * FROM evidence WHERE id IN ({marks}) ORDER BY id", ids
        ))
        relation_ids = sorted({row["relation_id"] for row in evidence if row["relation_id"] is not None})
        event_ids = sorted({row["event_id"] for row in evidence if row["event_id"] is not None})
        source_ids = sorted({row["source_id"] for row in evidence if row["source_id"] is not None})
        result = {
            "db": str(db),
            "evidence": evidence,
            "relations": rows(connection.execute(
                f"SELECT * FROM relations WHERE id IN ({','.join('?' for _ in relation_ids)}) ORDER BY id",
                relation_ids,
            )) if relation_ids else [],
            "events": rows(connection.execute(
                f"SELECT * FROM events WHERE id IN ({','.join('?' for _ in event_ids)}) ORDER BY id",
                event_ids,
            )) if event_ids else [],
            "sources": rows(connection.execute(
                f"SELECT * FROM sources WHERE id IN ({','.join('?' for _ in source_ids)}) ORDER BY id",
                source_ids,
            )) if source_ids else [],
        }
        print(json.dumps(result, ensure_ascii=False, indent=2))
        return 0
    finally:
        connection.close()


if __name__ == "__main__":
    raise SystemExit(main())
