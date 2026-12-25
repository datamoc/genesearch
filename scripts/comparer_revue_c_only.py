#!/usr/bin/env python3
"""Compare deux paquets C-only déjà filtrés, sans IDs des exclusions.

Usage : python comparer_revue_c_only.py ANCIEN.json NOUVEAU.json SORTIE.json
Les entrées ne contiennent que des IDs, owners, types et preuves ; aucun nom.
"""
import hashlib
import json
import sys
from collections import Counter
from pathlib import Path


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def main():
    if len(sys.argv) != 4:
        raise SystemExit('usage: comparer_revue_c_only.py ANCIEN.json NOUVEAU.json SORTIE.json')
    old_path, new_path, output_path = map(Path, sys.argv[1:])
    old = json.loads(old_path.read_text(encoding='utf-8'))
    new = json.loads(new_path.read_text(encoding='utf-8'))

    def relations(packet):
        return {row['id']: row for row in packet.get('relations', [])}

    old_rows, new_rows = relations(old), relations(new)
    old_ids, new_ids = set(old_rows), set(new_rows)

    def describe(relation_id, rows):
        row = rows[relation_id]
        return {
            'id': relation_id,
            'owner': row.get('owner'),
            'kind': row.get('kind'),
            'proof_ids': [proof.get('evidence_id') for proof in row.get('proofs', [])],
        }

    added = [describe(key, new_rows) for key in sorted(new_ids - old_ids)]
    removed = [describe(key, old_rows) for key in sorted(old_ids - new_ids)]
    result = {
        'local_sensitive': True,
        'old_sha256': sha256(old_path),
        'new_sha256': sha256(new_path),
        'old_included_count': len(old_ids),
        'new_included_count': len(new_ids),
        'added_count': len(added),
        'removed_count': len(removed),
        'retained_count': len(old_ids & new_ids),
        'added_by_owner': dict(Counter(row['owner'] for row in added)),
        'removed_by_owner': dict(Counter(row['owner'] for row in removed)),
        'added': added,
        'removed': removed,
        'privacy_note': 'Les paquets sources sont déjà filtrés ; aucun ID exclus est déduit ou diffusé.',
    }
    rendered = json.dumps(result, ensure_ascii=False, indent=2) + '\n'
    output_path.write_text(rendered, encoding='utf-8')
    print(rendered, end='')


if __name__ == '__main__':
    main()
