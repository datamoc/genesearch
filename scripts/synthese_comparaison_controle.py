#!/usr/bin/env python3
"""Agrège une comparaison de contrôles sans afficher noms, claims ou notes.

Usage : python synthese_comparaison_controle.py COMPARAISON.json [SORTIE.json]
La console et le fichier facultatif ne contiennent que des comptes et des IDs.
"""
import hashlib
import json
import sys
from collections import Counter
from pathlib import Path


def main():
    if len(sys.argv) not in (2, 3):
        raise SystemExit('usage: synthese_comparaison_controle.py COMPARAISON.json [SORTIE.json]')
    source = Path(sys.argv[1])
    comparison = json.loads(source.read_text(encoding='utf-8'))
    changes = comparison.get('relation_priority_changes', [])
    transitions = Counter((row.get('old'), row.get('new')) for row in changes)
    keys = ('relations_C_a_verifier', 'relations_sans_indice', 'relations_priorite_A')
    result = {
        'local_sensitive': True,
        'source_sha256': hashlib.sha256(source.read_bytes()).hexdigest(),
        'old_total': comparison.get('old_total'),
        'new_total': comparison.get('new_total'),
        'new_counts': comparison.get('new_counts'),
        'new_priorites': comparison.get('new_priorites'),
        'priority_change_count': len(changes),
        'priority_transitions': [
            {'old': old, 'new': new, 'count': count}
            for (old, new), count in sorted(transitions.items(),
                                            key=lambda item: (str(item[0][0]), str(item[0][1])))
        ],
        'comparisons': {key: comparison.get('comparisons', {}).get(key) for key in keys},
    }
    rendered = json.dumps(result, ensure_ascii=False, indent=2) + '\n'
    if len(sys.argv) == 3:
        Path(sys.argv[2]).write_text(rendered, encoding='utf-8')
    print(rendered, end='')


if __name__ == '__main__':
    main()
