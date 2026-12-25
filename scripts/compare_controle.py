#!/usr/bin/env python3
"""Compare deux rapports ; console sans noms ni claims, JSON local sensible."""
import hashlib
import json
import sys

LIST_KEYS = [
    'relations_priorite_A', 'relations_sans_indice', 'relations_C_a_verifier',
    'dates_A_divergentes', 'dates_A_A_divergentes',
    'dates_A_variantes_arbitrees', 'dates_A_A_variantes_arbitrees',
    'dates_B_divergentes', 'dates_B_avec_A_proche',
    'dates_B_sans_A_proche', 'dates_B_variantes_arbitrees',
    'lieux_A_divergents', 'unions_A_parentales', 'sens_deces_A',
    'ages_A_a_verifier', 'claims_ids_a_verifier',
]


def sha256(path):
    with open(path, 'rb') as handle:
        return hashlib.sha256(handle.read()).hexdigest()


def row_key(row):
    """Identifiant stable, sans exposer le chemin des alertes sans `id`."""
    if 'id' in row:
        return row['id']
    identity = json.dumps(
        {key: row.get(key) for key in ('type', 'source_id', 'path', 'event_id', 'relation_id')},
        ensure_ascii=False, sort_keys=True,
    )
    digest = hashlib.sha256(identity.encode('utf-8')).hexdigest()[:16]
    return f"{row.get('type', 'sans_type')}:{digest}"


def ids(rows):
    return {row_key(row) for row in rows}


def sorted_ids(values):
    """Tri les IDs numériques puis les empreintes textuelles."""
    return sorted(values, key=lambda value: (isinstance(value, str), value))


def main():
    if len(sys.argv) != 4:
        raise SystemExit('usage: compare_controle.py ANCIEN.json NOUVEAU.json SORTIE.json')
    old_path, new_path, output_path = sys.argv[1:]
    with open(old_path, encoding='utf-8') as handle:
        old = json.load(handle)
    with open(new_path, encoding='utf-8') as handle:
        new = json.load(handle)
    def priorities(report):
        return {row['id']: row.get('priority') for row in report['issues']
                if row['type'] == 'relation_sans_preuve'}

    old_priorities, new_priorities = priorities(old), priorities(new)
    priority_changes = [
        {'id': identifier, 'old': old_priorities.get(identifier),
         'new': new_priorities.get(identifier)}
        for identifier in sorted(set(old_priorities) | set(new_priorities))
        if old_priorities.get(identifier) != new_priorities.get(identifier)
    ]
    union_a_exclusions = [
        {'relation_id': row['id'], 'evidence_ids': row['indices_ecartes_conjoint_non_etabli']}
        for row in new['issues'] if row.get('indices_ecartes_conjoint_non_etabli')
    ]
    result = {
        'old_sha256': sha256(old_path),
        'new_sha256': sha256(new_path),
        'old_total': old['total'],
        'new_total': new['total'],
        'new_counts': new['counts'],
        'new_priorites': new['priorites_relations'],
        'missing_id_counts': {
            'old': sum('id' not in row for row in old['issues']),
            'new': sum('id' not in row for row in new['issues']),
        },
        'comparisons': {},
        'relation_priority_changes': priority_changes,
        'union_A_exclusions': union_a_exclusions,
        'new_issue_details': [],
        'removed_issue_details': [],
    }
    for key in LIST_KEYS:
        old_ids, new_ids = ids(old.get(key, [])), ids(new.get(key, []))
        result['comparisons'][key] = {
            'old': len(old_ids), 'new': len(new_ids),
            'added': sorted_ids(new_ids - old_ids),
            'removed': sorted_ids(old_ids - new_ids),
        }
    types = {row['type'] for row in old['issues'] + new['issues']}
    for kind in sorted(types):
        old_rows = [row for row in old['issues'] if row['type'] == kind]
        new_rows = [row for row in new['issues'] if row['type'] == kind]
        old_ids, new_ids = ids(old_rows), ids(new_rows)
        if old_ids != new_ids:
            result['comparisons']['issues:' + kind] = {
                'old': len(old_ids), 'new': len(new_ids),
                'added': sorted_ids(new_ids - old_ids),
                'removed': sorted_ids(old_ids - new_ids),
            }
        fields = ('type', 'id', 'event_id', 'relation_id', 'claim',
                  'event_date', 'source_id', 'notes')
        result['new_issue_details'].extend(
            {key: row[key] for key in fields if key in row}
            for row in new_rows if row_key(row) not in old_ids
        )
        result['removed_issue_details'].extend(
            {key: row[key] for key in fields if key in row}
            for row in old_rows if row_key(row) not in new_ids
        )
    with open(output_path, 'w', encoding='utf-8') as handle:
        json.dump(result, handle, ensure_ascii=False, indent=2)
        handle.write('\n')
    print(json.dumps(result['comparisons'], ensure_ascii=False, indent=2))
    print('PRIORITY_CHANGES')
    for row in result['relation_priority_changes']:
        print(json.dumps(row, ensure_ascii=False))
    print('UNION_A_EXCLUSIONS')
    for row in result['union_A_exclusions']:
        print(json.dumps(row, ensure_ascii=False))
    console_fields = ('type', 'id', 'event_id', 'relation_id', 'source_id')
    print('NEW_ISSUES')
    for row in result['new_issue_details']:
        print(json.dumps({key: row[key] for key in console_fields if key in row},
                         ensure_ascii=False))
    print('REMOVED_ISSUES')
    for row in result['removed_issue_details']:
        print(json.dumps({key: row[key] for key in console_fields if key in row},
                         ensure_ascii=False))


if __name__ == '__main__':
    main()
