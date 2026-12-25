"""Créer un instantané SQLite cohérent sans modifier la base source.

Usage : PYTHONIOENCODING=utf-8 python scripts/creer_instantane_sqlite.py arbre.db SORTIE.db
Le fichier de sortie est local et sensible. Tout écrasement est refusé.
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
    if len(sys.argv) != 3:
        raise SystemExit("usage: creer_instantane_sqlite.py arbre.db SORTIE.db")
    source_path = Path(sys.argv[1]).resolve()
    output_path = Path(sys.argv[2]).resolve()
    if output_path.exists():
        raise SystemExit("refus d'écraser un instantané existant : " + str(output_path))
    before = sha256(source_path)
    source = sqlite3.connect(source_path.as_uri() + "?mode=ro", uri=True)
    try:
        source.execute("PRAGMA query_only=ON")
        target = sqlite3.connect(output_path)
        try:
            source.backup(target)
            integrity = [row[0] for row in target.execute("PRAGMA integrity_check")]
            foreign_keys = target.execute("PRAGMA foreign_key_check").fetchall()
            counts = {
                table: target.execute(f"SELECT COUNT(*) FROM {table}").fetchone()[0]
                for table in ("persons", "events", "relations", "sources", "evidence", "research_log")
            }
            max_ids = {
                table: target.execute(f"SELECT COALESCE(MAX(id), 0) FROM {table}").fetchone()[0]
                for table in ("persons", "events", "relations", "sources", "evidence", "research_log")
            }
        finally:
            target.close()
    finally:
        source.close()
    after = sha256(source_path)
    result = {
        "source": str(source_path),
        "output": str(output_path),
        "source_sha256_before": before,
        "source_sha256_after": after,
        "source_stable_during_backup": before == after,
        "output_sha256": sha256(output_path),
        "integrity_check": integrity,
        "integrity_ok": integrity == ["ok"],
        "foreign_key_violation_count": len(foreign_keys),
        "counts": counts,
        "max_ids": max_ids,
    }
    print(json.dumps(result, ensure_ascii=False, indent=2))
    return 0 if result["integrity_ok"] and not foreign_keys else 1


if __name__ == "__main__":
    sys.exit(main())
