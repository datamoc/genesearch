#!/usr/bin/env python3
"""Instantané local en lecture seule des preuves A à documenter.

Aucune écriture SQLite. Le JSON produit est sensible et reste dans travail/.
"""
import hashlib
import json
import sqlite3
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path("C:/dev/genesearch")
DB = ROOT / "arbre.db"
OUT = ROOT / "travail" / "rapports" / "inspection_preuves_a_transcription_20261225_post.json"
EVIDENCE_IDS = (15111, 15112, 15217, 15301)


def sha256():
    digest = hashlib.sha256()
    with DB.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def rows(cursor):
    names = [item[0] for item in cursor.description]
    return [dict(zip(names, row)) for row in cursor.fetchall()]


def by_ids(connection, table, column, values):
    values = sorted(set(value for value in values if value is not None))
    if not values:
        return []
    placeholders = ",".join("?" * len(values))
    return rows(connection.execute(
        f"SELECT * FROM {table} WHERE {column} IN ({placeholders}) ORDER BY {column}",
        values,
    ))


def main():
    before = sha256()
    connection = sqlite3.connect(f"file:{DB.as_posix()}?mode=ro", uri=True)
    try:
        connection.execute("PRAGMA query_only=ON")
        evidence = by_ids(connection, "evidence", "id", EVIDENCE_IDS)
        source_ids = [row["source_id"] for row in evidence]
        event_ids = [row["event_id"] for row in evidence]
        relation_ids = [row["relation_id"] for row in evidence]
        events = by_ids(connection, "events", "id", event_ids)
        relations = by_ids(connection, "relations", "id", relation_ids)
        person_ids = [row["person_id"] for row in events]
        for row in relations:
            person_ids.extend((row["person_a"], row["person_b"]))
        linked_event_ids = [row["id"] for row in events]
        linked_relation_ids = [row["id"] for row in relations]
        concurrent = []
        if linked_event_ids:
            placeholders = ",".join("?" * len(linked_event_ids))
            concurrent.extend(rows(connection.execute(
                f"SELECT * FROM evidence WHERE event_id IN ({placeholders}) ORDER BY id",
                linked_event_ids,
            )))
        if linked_relation_ids:
            placeholders = ",".join("?" * len(linked_relation_ids))
            concurrent.extend(rows(connection.execute(
                f"SELECT * FROM evidence WHERE relation_id IN ({placeholders}) ORDER BY id",
                linked_relation_ids,
            )))
        report = {
            "created_utc": datetime.now(timezone.utc).isoformat(),
            "db_sha256_before": before,
            "integrity_check": connection.execute("PRAGMA integrity_check").fetchone()[0],
            "foreign_key_violations": len(connection.execute("PRAGMA foreign_key_check").fetchall()),
            "target_evidence_ids": list(EVIDENCE_IDS),
            "evidence": evidence,
            "events": events,
            "relations": relations,
            "persons": by_ids(connection, "persons", "id", person_ids),
            "sources": by_ids(connection, "sources", "id", source_ids),
            "all_evidence_on_target_events_and_relations": concurrent,
        }
    finally:
        connection.close()
    report["db_sha256_after"] = sha256()
    OUT.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({
        "output": str(OUT),
        "integrity_check": report["integrity_check"],
        "foreign_key_violations": report["foreign_key_violations"],
        "target_evidence_found": [row["id"] for row in evidence],
        "events": len(events),
        "relations": len(relations),
        "sources": len(report["sources"]),
        "linked_evidence_rows": len(concurrent),
        "db_sha256_before": before,
        "db_sha256_after": report["db_sha256_after"],
    }, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
