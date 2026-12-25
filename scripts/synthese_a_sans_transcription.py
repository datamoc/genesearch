#!/usr/bin/env python3
"""Synthèse des preuves A sans transcription, sans afficher noms ni notes.

Usage : python synthese_a_sans_transcription.py ANCIEN.json NOUVEAU.json SORTIE.json
Le JSON local contient uniquement des comptes et des IDs.
"""
import hashlib
import json
import sys
from collections import Counter
from pathlib import Path


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def proof_rows(report):
    return {row['id']: row for row in report.get('issues', [])
            if row.get('type') == 'A_sans_transcription'}


def main():
    if len(sys.argv) != 4:
        raise SystemExit('usage: synthese_a_sans_transcription.py ANCIEN.json NOUVEAU.json SORTIE.json')
    old_path, new_path, output_path = map(Path, sys.argv[1:])
    old_report = json.loads(old_path.read_text(encoding='utf-8'))
    new_report = json.loads(new_path.read_text(encoding='utf-8'))
    old_rows, new_rows = proof_rows(old_report), proof_rows(new_report)
    old_ids, new_ids = set(old_rows), set(new_rows)
    added = [new_rows[key] for key in sorted(new_ids - old_ids)]
    direct = [row for row in added if row.get('relation_id') is not None]
    result = {
        'local_sensitive': True,
        'old_sha256': sha256(old_path),
        'new_sha256': sha256(new_path),
        'old_count': len(old_ids),
        'new_count': len(new_ids),
        'added_count': len(added),
        'removed_count': len(old_ids - new_ids),
        'added_direct_relation_count': len(direct),
        'added_event_count': sum(row.get('event_id') is not None for row in added),
        'added_local_file_null_count': sum(not row.get('local_file') for row in added),
        'added_by_reader': dict(Counter(str(row.get('reader')) for row in added)),
        'added_top_source_ids': [ {'source_id': key, 'count': value}
                                  for key, value in Counter(row.get('source_id') for row in added).most_common(20) ],
        'added_direct_relations': [
            {'proof_id': row['id'], 'relation_id': row.get('relation_id'),
             'source_id': row.get('source_id'), 'local_file_null': not row.get('local_file')}
            for row in direct
        ],
        'added_proof_ids': sorted(new_ids - old_ids),
        'removed_proof_ids': sorted(old_ids - new_ids),
    }
    rendered = json.dumps(result, ensure_ascii=False, indent=2) + '\n'
    output_path.write_text(rendered, encoding='utf-8')
    print(json.dumps({key: value for key, value in result.items()
                      if key not in ('added_proof_ids', 'removed_proof_ids')},
                     ensure_ascii=False, indent=2))


if __name__ == '__main__':
    main()
