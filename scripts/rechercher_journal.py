"""Rechercher dans research_log en lecture seule, avec une petite limite.

Usage : PYTHONIOENCODING=utf-8 python rechercher_journal.py arbre.db TERME [TERME ...] --limite 20
"""
import hashlib
import json
import sqlite3
import sys
from pathlib import Path


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def main():
    args = sys.argv[1:]
    limit = 20
    if "--limite" in args:
        index = args.index("--limite")
        limit = int(args[index + 1])
        del args[index:index + 2]
    if len(args) < 2:
        raise SystemExit("usage: python rechercher_journal.py arbre.db TERME [TERME ...] [--limite 20]")
    path = Path(args[0]).resolve()
    terms = args[1:]
    before = sha256(path)
    connection = sqlite3.connect(f"file:{path.as_posix()}?mode=ro", uri=True)
    connection.row_factory = sqlite3.Row
    try:
        connection.execute("PRAGMA query_only=ON")
        connection.execute("BEGIN")
        rows = []
        for term in terms:
            pattern = f"%{term}%"
            found = connection.execute(
                """SELECT * FROM research_log
                   WHERE base LIKE ? OR query LIKE ? OR period LIKE ? OR result LIKE ? OR next_step LIKE ?
                   ORDER BY id DESC LIMIT ?""",
                (pattern, pattern, pattern, pattern, pattern, limit),
            ).fetchall()
            rows.extend(dict(row) for row in found)
        unique = {row["id"]: row for row in rows}
        result = {
            "db_sha256_before": before,
            "terms": terms,
            "rows": [unique[key] for key in sorted(unique)],
        }
        connection.rollback()
    finally:
        connection.close()
    result["db_sha256_after"] = sha256(path)
    result["stable"] = before == result["db_sha256_after"]
    print(json.dumps(result, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
