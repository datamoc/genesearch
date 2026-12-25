#!/usr/bin/env python3
"""Extrait local en lecture seule pour revue statique des preuves récentes."""
import hashlib
import json
import sqlite3
import sys


def main():
    if len(sys.argv) != 4:
        raise SystemExit('usage: extraire_preuves_recentes.py MIN_PREUVE_ID MIN_LOG_ID SORTIE.json')
    min_proof, min_log, output = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
    with open('arbre.db', 'rb') as handle:
        db_hash = hashlib.sha256(handle.read()).hexdigest()
    con = sqlite3.connect('file:arbre.db?mode=ro', uri=True)
    con.row_factory = sqlite3.Row
    rows = con.execute('''
        SELECT e.id, e.claim, e.certainty, e.notes,
               e.event_id, e.relation_id, e.source_id,
               s.label AS source_label, s.reference AS source_reference,
               s.local_file AS source_local_file,
               ev.person_id, ev.kind AS event_kind, ev.date AS event_date,
               ev.place AS event_place, p.full_name AS person_name,
               r.person_a, r.person_b, r.kind AS relation_kind,
               pa.full_name AS person_a_name, pb.full_name AS person_b_name
        FROM evidence e
        LEFT JOIN sources s ON s.id = e.source_id
        LEFT JOIN events ev ON ev.id = e.event_id
        LEFT JOIN persons p ON p.id = ev.person_id
        LEFT JOIN relations r ON r.id = e.relation_id
        LEFT JOIN persons pa ON pa.id = r.person_a
        LEFT JOIN persons pb ON pb.id = r.person_b
        WHERE e.id >= ? ORDER BY e.id
    ''', (min_proof,)).fetchall()
    logs = con.execute('''
        SELECT id, searched_on, base, query, period, result, next_step
        FROM research_log WHERE id >= ? ORDER BY id
    ''', (min_log,)).fetchall()
    counts = con.execute('''
        SELECT certainty, COUNT(*) FROM evidence WHERE id >= ?
        GROUP BY certainty ORDER BY certainty
    ''', (min_proof,)).fetchall()
    con.close()
    payload = {
        'db_sha256': db_hash,
        'min_proof_id': min_proof,
        'min_log_id': min_log,
        'counts_by_certitude': {row[0]: row[1] for row in counts},
        'research_logs': [dict(row) for row in logs],
        'evidence': [dict(row) for row in rows],
    }
    with open(output, 'w', encoding='utf-8') as handle:
        json.dump(payload, handle, ensure_ascii=False, indent=2)
        handle.write('\n')
    print(json.dumps({'output': output, 'db_sha256': db_hash,
                      'evidence': len(rows), 'logs': len(logs),
                      'counts': payload['counts_by_certitude']}, ensure_ascii=False))


if __name__ == '__main__':
    main()
