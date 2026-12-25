"""Lire les dernières lignes de research_log sans écrire dans SQLite.

Usage : python lire_journal.py arbre.db [NOMBRE]
"""
import json
import sqlite3
import sys
from pathlib import Path


def main():
    if len(sys.argv) not in (2, 3):
        raise SystemExit("usage: python lire_journal.py arbre.db [NOMBRE]")
    limit = int(sys.argv[2]) if len(sys.argv) == 3 else 12
    if not 1 <= limit <= 1000:
        raise SystemExit("NOMBRE doit être entre 1 et 1000")
    path = Path(sys.argv[1]).resolve()
    connection = sqlite3.connect(
        f"file:{path.as_posix()}?mode=ro", uri=True
    )
    connection.row_factory = sqlite3.Row
    try:
        connection.execute("PRAGMA query_only=ON")
        connection.execute("BEGIN")
        rows = connection.execute(
            """SELECT id, searched_on, base, query, period, result, next_step
               FROM research_log ORDER BY id DESC LIMIT ?""",
            (limit,),
        ).fetchall()
        print(json.dumps(
            {"db": str(path), "rows": [dict(row) for row in rows]},
            ensure_ascii=False,
            indent=2,
        ))
        connection.rollback()
    finally:
        connection.close()


if __name__ == "__main__":
    main()
