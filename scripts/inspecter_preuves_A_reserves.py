"""Instantané local en lecture seule des preuves A avec réserves.

Aucune écriture SQLite. Le JSON produit est sensible et reste dans travail/.
"""
import hashlib
import json
import sqlite3
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path("C:/dev/genesearch")
DB = ROOT / "arbre.db"
OUT = ROOT / "travail" / "rapports" / "etat_preuves_A_reserves_20261224.json"
EVIDENCE_IDS = (14049, 14050, 14051, 14054, 14055, 14056, 14057, 14058, 14059, 14065, 14068, 14069)
RELATION_IDS = (246, 261, 266, 274, 275, 323, 324, 366, 367, 368, 1299, 1300)


def sha256():
    digest = hashlib.sha256()
    with DB.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def rows(cursor):
    names = [item[0] for item in cursor.description]
    return [dict(zip(names, row)) for row in cursor.fetchall()]


before = sha256()
connection = sqlite3.connect(f"file:{DB.as_posix()}?mode=ro", uri=True)
try:
    connection.execute("BEGIN")
    report = {
        "created_utc": datetime.now(timezone.utc).isoformat(),
        "db_sha256_before": before,
        "integrity_check": connection.execute("PRAGMA integrity_check").fetchone()[0],
        "foreign_key_violations": len(connection.execute("PRAGMA foreign_key_check").fetchall()),
        "counts": {},
        "evidence_schema": rows(connection.execute("PRAGMA table_info(evidence)")),
        "evidence": rows(connection.execute(
            f"SELECT * FROM evidence WHERE id IN ({','.join('?' * len(EVIDENCE_IDS))}) ORDER BY id",
            EVIDENCE_IDS,
        )),
        "relations": rows(connection.execute(
            f"SELECT * FROM relations WHERE id IN ({','.join('?' * len(RELATION_IDS))}) ORDER BY id",
            RELATION_IDS,
        )),
        "latest_research_log": rows(connection.execute(
            "SELECT * FROM research_log ORDER BY rowid DESC LIMIT 8"
        )),
    }
    for table in ("persons", "relations", "events", "evidence", "sources", "research_log", "help_requests"):
        report["counts"][table] = connection.execute(f"SELECT COUNT(*) FROM {table}").fetchone()[0]
    connection.rollback()
finally:
    connection.close()
report["db_sha256_after"] = sha256()
OUT.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
print(json.dumps({
    "output": str(OUT),
    "integrity_check": report["integrity_check"],
    "foreign_key_violations": report["foreign_key_violations"],
    "counts": report["counts"],
    "evidence_rows": len(report["evidence"]),
    "relation_rows": len(report["relations"]),
    "db_sha256_before": before,
    "db_sha256_after": report["db_sha256_after"],
}, ensure_ascii=False, indent=2))
