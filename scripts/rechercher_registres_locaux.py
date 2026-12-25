"""Rechercher des registres dans l'index local, en lecture seule.

Usage depuis C:/dev/genesearch :
    PYTHONIOENCODING=utf-8 python scripts/rechercher_registres_locaux.py TERME [TERME ...]
Aucun réseau et aucune écriture. Les comptes d'images portent sur les fichiers déjà en cache.
"""
import json
import sqlite3
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
INDEX = ROOT / "tmp" / "cache_web" / "index.db"
IMAGES = ROOT / "tmp" / "cache_web" / "images"


def main():
    if len(sys.argv) < 2:
        raise SystemExit("usage: rechercher_registres_locaux.py TERME [TERME ...]")
    terms = sys.argv[1:]
    connection = sqlite3.connect(f"file:{INDEX.as_posix()}?mode=ro", uri=True)
    connection.row_factory = sqlite3.Row
    try:
        connection.execute("PRAGMA query_only=ON")
        clauses = []
        params = []
        for term in terms:
            clauses.append("(upper(titre) LIKE upper(?) OR upper(dossier) LIKE upper(?))")
            params.extend((f"%{term}%", f"%{term}%"))
        rows = [dict(row) for row in connection.execute(
            "SELECT ark, titre, dossier FROM registres WHERE " + " OR ".join(clauses) + " ORDER BY titre, ark",
            params,
        )]
        connection.rollback()
    finally:
        connection.close()
    for row in rows:
        directory = IMAGES / row["ark"]
        row["image_count"] = len([p for p in directory.iterdir() if p.is_file()]) if directory.is_dir() else 0
        row["files"] = sorted(p.name for p in directory.iterdir() if p.is_file()) if directory.is_dir() else []
    print(json.dumps({"terms": terms, "count": len(rows), "registers": rows}, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
