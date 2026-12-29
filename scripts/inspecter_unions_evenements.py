#!/usr/bin/env python3
"""Inspecte les preuves d'événement de mariage pour des relations « époux ».

Usage : python scripts/inspecter_unions_evenements.py BASE.db ID_RELATION [...] > SORTIE.json

Lecture seule, transaction et hash avant/après. Pour chaque union, liste les
preuves attachées à la relation puis les événements « mariage » des deux
personnes et leurs preuves. Les autres types de relations sont seulement listés.
Sortie locale sensible.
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


def dicts(cursor):
    return [dict(row) for row in cursor.fetchall()]


def main():
    if len(sys.argv) < 3:
        raise SystemExit(__doc__)
    db_path = Path(sys.argv[1]).resolve()
    relation_ids = [int(value) for value in sys.argv[2:]]
    hash_before = sha256(db_path)
    connection = sqlite3.connect(db_path.as_uri() + "?mode=ro", uri=True)
    connection.row_factory = sqlite3.Row
    try:
        connection.execute("BEGIN")
        marks = ",".join("?" for _ in relation_ids)
        relations = dicts(connection.execute(
            f"SELECT * FROM relations WHERE id IN ({marks}) ORDER BY id", relation_ids))
        results = []
        for relation in relations:
            relation_id = relation["id"]
            item = {
                "relation": relation,
                "relation_evidence": dicts(connection.execute(
                    "SELECT id, certainty, source_id, notes FROM evidence WHERE relation_id=? ORDER BY id",
                    (relation_id,))),
                "event_analysis": None,
            }
            if relation["kind"] == "époux":
                pair = (relation["person_a"], relation["person_b"])
                events = dicts(connection.execute(
                    """SELECT id, person_id, kind, date, place FROM events
                       WHERE person_id IN (?, ?) AND kind='mariage' ORDER BY id""", pair))
                for event in events:
                    event["evidence"] = dicts(connection.execute(
                        """SELECT e.id, e.certainty, e.source_id, e.notes,
                                  s.label AS source_label, s.reference AS source_reference,
                                  s.local_file AS source_local_file, s.url AS source_url
                           FROM evidence e LEFT JOIN sources s ON s.id=e.source_id
                           WHERE e.event_id=? ORDER BY e.id""", (event["id"],)))
                item["event_analysis"] = {
                    "person_ids": pair,
                    "marriage_events": events,
                    "note": "Événements de mariage des deux personnes ; ne prouve pas à lui seul que les événements concernent le même couple sans recoupement des identités.",
                }
            results.append(item)
        hash_after = sha256(db_path)
        print(json.dumps({
            "db": str(db_path),
            "db_sha256_before": hash_before,
            "db_sha256_after": hash_after,
            "stable": hash_before == hash_after,
            "results": results,
        }, ensure_ascii=False, indent=2))
        return 0
    finally:
        connection.close()


if __name__ == "__main__":
    raise SystemExit(main())
