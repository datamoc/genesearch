"""Vérification read-only des relations C-only d'un rapport controle_preuves.

Usage : python verifier_relations_c.py arbre.db RAPPORT.json SORTIE.json
La console ne donne que des comptes ; le JSON local contient les IDs, sans noms.
"""
import hashlib
import json
import sqlite3
import sys
from collections import Counter, defaultdict
from pathlib import Path

# IDs récents encore attendus C-only : 273 et 313 ont depuis reçu des preuves A directes.
EXPECTED_RECENT = {180, 210, 264, 322}


def sha256(path):
    digest = hashlib.sha256()
    with open(path, 'rb') as handle:
        for block in iter(lambda: handle.read(1024 * 1024), b''):
            digest.update(block)
    return digest.hexdigest()


def main():
    if len(sys.argv) != 4:
        raise SystemExit('usage: verifier_relations_c.py arbre.db RAPPORT.json SORTIE.json')
    db_path, report_path, output_path = map(Path, sys.argv[1:])
    before = sha256(db_path)
    report = json.loads(report_path.read_text(encoding='utf-8'))
    reported = {row['id']: row for row in report.get('relations_C_a_verifier', [])}
    uri = 'file:' + str(db_path.resolve()).replace('\\', '/') + '?mode=ro'
    con = sqlite3.connect(uri, uri=True)
    con.row_factory = sqlite3.Row
    direct = defaultdict(list)
    relations = {}
    try:
        con.execute('PRAGMA query_only=ON')
        con.execute('BEGIN')
        for row in con.execute('SELECT id, person_a, person_b, kind FROM relations'):
            relations[row['id']] = dict(row)
        for row in con.execute(
                'SELECT relation_id, id AS evidence_id, certainty FROM evidence '
                'WHERE relation_id IS NOT NULL ORDER BY relation_id, id'):
            direct[row['relation_id']].append((row['evidence_id'], row['certainty']))
        integrity = con.execute('PRAGMA integrity_check').fetchone()[0]
        fk_errors = con.execute('PRAGMA foreign_key_check').fetchall()
        con.rollback()
    finally:
        con.close()
    after = sha256(db_path)
    actual = {relation_id for relation_id, proofs in direct.items()
              if proofs and all(str(certainty or '').upper() == 'C'
                                for _, certainty in proofs)}
    reported_ids = set(reported)
    row_errors = []
    for relation_id, issue in sorted(reported.items()):
        expected_proofs = [evidence_id for evidence_id, _ in direct.get(relation_id, [])]
        actual_proofs = [proof.get('evidence_id') for proof in issue.get('preuves_C', [])]
        relation = relations.get(relation_id)
        if (relation is None or not issue.get('prive') or not expected_proofs
                or actual_proofs != expected_proofs
                or issue.get('person_a') != relation['person_a']
                or issue.get('person_b') != relation['person_b']
                or issue.get('kind') != relation['kind']):
            row_errors.append(relation_id)
    result = {
        'local_sensitive': True,
        'db_sha256_before': before,
        'db_sha256_after': after,
        'stable': before == after,
        'integrity_ok': integrity == 'ok',
        'foreign_key_error_count': len(fk_errors),
        'report_sha256': sha256(report_path),
        'reported_count': len(reported_ids),
        'actual_c_only_count': len(actual),
        'missing_in_report': sorted(actual - reported_ids),
        'extra_in_report': sorted(reported_ids - actual),
        'row_errors': row_errors,
        'expected_recent_ids_missing': sorted(EXPECTED_RECENT - reported_ids),
        'kind_counts': dict(Counter(relations[relation_id]['kind']
                                    for relation_id in reported_ids if relation_id in relations)),
        'direct_c_proof_count': sum(len(direct[relation_id]) for relation_id in reported_ids),
        'relation_ids': sorted(reported_ids),
    }
    result['valid'] = (
        result['stable'] and result['integrity_ok'] and not fk_errors
        and not result['missing_in_report'] and not result['extra_in_report']
        and not row_errors and not result['expected_recent_ids_missing']
    )
    output_path.write_text(json.dumps(result, ensure_ascii=False, indent=2) + '\n',
                           encoding='utf-8')
    print(json.dumps({key: value for key, value in result.items()
                      if key not in ('relation_ids', 'local_sensitive')},
                     ensure_ascii=False, indent=2))
    return 0 if result['valid'] else 1


if __name__ == '__main__':
    sys.exit(main())
