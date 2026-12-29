#!/usr/bin/env python3
"""Comptes et IDs maximaux d'une base SQLite, en lecture seule.

Usage : python scripts/compter_tables.py BASE.db
"""
from __future__ import annotations

import json
import sqlite3
import sys
from pathlib import Path

TABLES = ("persons", "events", "relations", "sources", "evidence", "research_log")


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    db = Path(sys.argv[1]).resolve()
    connection = sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)
    try:
        connection.execute("BEGIN")
        counts = {table: connection.execute(f"SELECT count(*) FROM {table}").fetchone()[0] for table in TABLES}
        max_ids = {table: connection.execute(f"SELECT max(id) FROM {table}").fetchone()[0] for table in TABLES}
        print(json.dumps({"db": str(db), "counts": counts, "max_ids": max_ids}, ensure_ascii=False, indent=2))
        return 0
    finally:
        connection.close()


if __name__ == "__main__":
    raise SystemExit(main())
