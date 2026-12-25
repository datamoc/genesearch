"""Compare une base corrigée à sa sauvegarde, hors changements explicitement autorisés."""
import json
import sqlite3
import sys
from pathlib import Path

EVIDENCE_IDS = (13945, 14022, 14023, 14027, 14038)


def connect(path):
    con = sqlite3.connect(f'file:{Path(path).resolve()}?mode=ro', uri=True)
    con.row_factory = sqlite3.Row
    con.execute('PRAGMA query_only=ON')
    return con


def rows(con, sql, args=()):
    return [dict(row) for row in con.execute(sql, args)]


def quoted(name):
    return '"' + name.replace('"', '""') + '"'


def except_count(con, left, right, where=''):
    return con.execute(
        f'SELECT count(*) FROM (SELECT * FROM {left} {where} '
        f'EXCEPT SELECT * FROM {right} {where})').fetchone()[0]


def main():
    if len(sys.argv) != 4:
        raise SystemExit('usage: verifier_correction_notes.py ORIGINAL.db CORRIGEE.db SORTIE.json')
    original, corrected, output = sys.argv[1:]
    con = connect(corrected)
    con.execute('ATTACH DATABASE ? AS orig', (str(Path(original).resolve()),))
    tables = [r[0] for r in con.execute(
        "SELECT name FROM main.sqlite_master WHERE type='table' "
        "AND name NOT LIKE 'sqlite_%' ORDER BY name")]
    ids_sql = ','.join(str(i) for i in EVIDENCE_IDS)
    differences = {}
    unchanged_tables = []
    for table in tables:
        q = quoted(table)
        if table == 'evidence':
            where = f'WHERE id NOT IN ({ids_sql})'
            forward = except_count(con, f'main.{q}', f'orig.{q}', where)
            backward = except_count(con, f'orig.{q}', f'main.{q}', where)
            differences[table] = {'hors_cibles_avant_apres': forward,
                                  'hors_cibles_apres_avant': backward}
        elif table == 'sources':
            where = 'WHERE id<>1917'
            forward = except_count(con, f'main.{q}', f'orig.{q}', where)
            backward = except_count(con, f'orig.{q}', f'main.{q}', where)
            differences[table] = {'hors_cible_avant_apres': forward,
                                  'hors_cible_apres_avant': backward}
        elif table == 'research_log':
            differences[table] = {
                ' suppressions_ou_modifications'.strip(): except_count(con, f'orig.{q}', f'main.{q}'),
                'ajouts': except_count(con, f'main.{q}', f'orig.{q}'),
            }
        else:
            forward = except_count(con, f'main.{q}', f'orig.{q}')
            backward = except_count(con, f'orig.{q}', f'main.{q}')
            differences[table] = {'avant_apres': forward, 'apres_avant': backward}
            if forward == 0 and backward == 0:
                unchanged_tables.append(table)
    evidence_targets = []
    for proof_id in EVIDENCE_IDS:
        before = dict(con.execute('SELECT * FROM orig.evidence WHERE id=?', (proof_id,)).fetchone())
        after = dict(con.execute('SELECT * FROM main.evidence WHERE id=?', (proof_id,)).fetchone())
        before_without_notes = {k: v for k, v in before.items() if k != 'notes'}
        after_without_notes = {k: v for k, v in after.items() if k != 'notes'}
        evidence_targets.append({
            'id': proof_id,
            'autres_champs_identiques': before_without_notes == after_without_notes,
            'avant': before,
            'apres': after,
        })
    source_before = dict(con.execute('SELECT * FROM orig.sources WHERE id=1917').fetchone())
    source_after = dict(con.execute('SELECT * FROM main.sources WHERE id=1917').fetchone())
    source_other_fields_identical = (
        {k: v for k, v in source_before.items() if k != 'local_file'}
        == {k: v for k, v in source_after.items() if k != 'local_file'})
    new_logs = rows(con, 'SELECT * FROM main.research_log EXCEPT SELECT * FROM orig.research_log')
    fk_errors = rows(con, 'PRAGMA main.foreign_key_check')
    integrity = con.execute('PRAGMA main.integrity_check').fetchone()[0]
    expected_differences_ok = all(
        value == 0
        for table, counts in differences.items()
        for key, value in counts.items()
        if not (table == 'research_log' and key == 'ajouts')
    )
    stable = (
        integrity == 'ok' and not fk_errors and expected_differences_ok
        and differences['research_log']['ajouts'] == 1
        and all(item['autres_champs_identiques'] for item in evidence_targets)
        and source_other_fields_identical
    )
    result = {
        'stable': stable,
        'integrity_ok': integrity == 'ok',
        'foreign_key_errors': fk_errors,
        'differences': differences,
        'tables_strictement_inchangees': unchanged_tables,
        'preuves_cibles': evidence_targets,
        'source_1917_avant': source_before,
        'source_1917_apres': source_after,
        'source_1917_autres_champs_identiques': source_other_fields_identical,
        'nouveaux_journaux': new_logs,
    }
    Path(output).write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding='utf-8')
    print(json.dumps({'stable': stable, 'output': output,
                      'differences': differences,
                      'nouveaux_journaux': len(new_logs)}, ensure_ascii=False, indent=2))
    con.close()
    if not stable:
        raise SystemExit(1)


if __name__ == '__main__':
    main()
