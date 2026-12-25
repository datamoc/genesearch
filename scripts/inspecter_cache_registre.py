"""Inspecter en lecture seule les métadonnées locales d’un registre AD12.

Usage : python scripts/inspecter_cache_registre.py tmp/cache_web/index.db ARK
Aucun réseau et aucune écriture.
"""
import json
import sqlite3
import sys
from pathlib import Path


def main():
    if len(sys.argv) != 3:
        raise SystemExit("usage: python inspecter_cache_registre.py index.db ARK")
    path = Path(sys.argv[1]).resolve()
    ark = sys.argv[2]
    connection = sqlite3.connect(f"file:{path.as_posix()}?mode=ro", uri=True)
    connection.row_factory = sqlite3.Row
    try:
        connection.execute("PRAGMA query_only=ON")
        connection.execute("BEGIN")
        registre = connection.execute(
            "SELECT * FROM registres WHERE ark = ?", (ark,)
        ).fetchone()
        pages = connection.execute(
            """SELECT url, titre, texte, lu_le, agent FROM pages
               WHERE url LIKE ? OR texte LIKE ? ORDER BY lu_le""",
            (f"%{ark}%", f"%{ark}%"),
        ).fetchall()
        print(json.dumps({
            "registre": dict(registre) if registre else None,
            "pages": [dict(page) for page in pages],
        }, ensure_ascii=False, indent=2))
        connection.rollback()
    finally:
        connection.close()


if __name__ == "__main__":
    main()
