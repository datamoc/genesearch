"""Compare le paquet oldest-A à sa référence, ligne par ligne.

Usage : PYTHONIOENCODING=utf-8 python verifier_correction_oldest_A.py REFERENCE.db CORRIGEE.db SORTIE.json
"""
import json
import sqlite3
import sys
from pathlib import Path

from corriger_preuves_oldest_A_20261224 import (
    EVIDENCE_IDS,
    LOG_VALUES,
    expected_evidence_row,
    expected_source_row,
    sha256,
)


def connect(path):
    connection = sqlite3.connect(f"file:{Path(path).resolve().as_posix()}?mode=ro", uri=True)
    connection.row_factory = sqlite3.Row
    connection.execute("PRAGMA query_only=ON")
    return connection


def rows(connection, sql, args=()):
    return [dict(row) for row in connection.execute(sql, args)]


def quoted(name):
    return '"' + name.replace('"', '""') + '"'


def except_count(connection, left, right, where=""):
    return connection.execute(
        f"SELECT count(*) FROM (SELECT * FROM {left} {where} "
        f"EXCEPT SELECT * FROM {right} {where})"
    ).fetchone()[0]


def main():
    if len(sys.argv) != 4:
        raise SystemExit("usage: verifier_correction_oldest_A.py REFERENCE.db CORRIGEE.db SORTIE.json")
    reference, corrected, output = sys.argv[1:]
    con = connect(corrected)
    con.execute("ATTACH DATABASE ? AS orig", (str(Path(reference).resolve()),))
    tables = [row[0] for row in con.execute(
        "SELECT name FROM main.sqlite_master WHERE type='table' "
        "AND name NOT LIKE 'sqlite_%' ORDER BY name"
    )]
    ids_sql = ",".join(str(value) for value in EVIDENCE_IDS)
    differences = {}
    unchanged_tables = []
    for table in tables:
        name = quoted(table)
        if table == "evidence":
            where = f"WHERE id NOT IN ({ids_sql})"
            differences[table] = {
                "hors_cibles_avant_apres": except_count(con, f"main.{name}", f"orig.{name}", where),
                "hors_cibles_apres_avant": except_count(con, f"orig.{name}", f"main.{name}", where),
            }
        elif table == "sources":
            where = "WHERE id<>1546"
            differences[table] = {
                "hors_cible_avant_apres": except_count(con, f"main.{name}", f"orig.{name}", where),
                "hors_cible_apres_avant": except_count(con, f"orig.{name}", f"main.{name}", where),
            }
        elif table == "research_log":
            differences[table] = {
                "suppressions_ou_modifications": except_count(con, f"orig.{name}", f"main.{name}"),
                "ajouts": except_count(con, f"main.{name}", f"orig.{name}"),
            }
        else:
            forward = except_count(con, f"main.{name}", f"orig.{name}")
            backward = except_count(con, f"orig.{name}", f"main.{name}")
            differences[table] = {"avant_apres": forward, "apres_avant": backward}
            if forward == 0 and backward == 0:
                unchanged_tables.append(table)

    evidence_targets = []
    for proof_id in EVIDENCE_IDS:
        before = dict(con.execute("SELECT * FROM orig.evidence WHERE id=?", (proof_id,)).fetchone())
        after = dict(con.execute("SELECT * FROM main.evidence WHERE id=?", (proof_id,)).fetchone())
        expected = expected_evidence_row(proof_id, before)
        evidence_targets.append({
            "id": proof_id,
            "ligne_attendue_exacte": after == expected,
            "avant": before,
            "apres": after,
            "attendu": expected,
        })
    source_before = dict(con.execute("SELECT * FROM orig.sources WHERE id=1546").fetchone())
    source_after = dict(con.execute("SELECT * FROM main.sources WHERE id=1546").fetchone())
    source_expected = expected_source_row(source_before)
    new_logs = rows(con, "SELECT * FROM main.research_log EXCEPT SELECT * FROM orig.research_log")
    log_expected = len(new_logs) == 1 and all(
        new_logs[0].get(key) == value for key, value in LOG_VALUES.items()
    )
    fk_errors = rows(con, "PRAGMA main.foreign_key_check")
    integrity = con.execute("PRAGMA main.integrity_check").fetchone()[0]
    expected_differences_ok = all(
        value == 0
        for table, counts in differences.items()
        for key, value in counts.items()
        if not (table == "research_log" and key == "ajouts")
    )
    stable = (
        integrity == "ok"
        and not fk_errors
        and expected_differences_ok
        and differences["research_log"]["ajouts"] == 1
        and log_expected
        and all(item["ligne_attendue_exacte"] for item in evidence_targets)
        and source_after == source_expected
    )
    result = {
        "stable": stable,
        "reference_sha256": sha256(reference),
        "corrigee_sha256": sha256(corrected),
        "integrity_ok": integrity == "ok",
        "foreign_key_errors": fk_errors,
        "differences": differences,
        "tables_strictement_inchangees": unchanged_tables,
        "preuves_cibles": evidence_targets,
        "source_1546_avant": source_before,
        "source_1546_apres": source_after,
        "source_1546_attendu": source_expected,
        "journal_attendu_exact": log_expected,
        "nouveaux_journaux": new_logs,
    }
    Path(output).write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({
        "stable": stable,
        "output": output,
        "differences": differences,
        "preuves_exactes": [item["ligne_attendue_exacte"] for item in evidence_targets],
        "source_exacte": source_after == source_expected,
        "journal_exact": log_expected,
        "nouveaux_journaux": len(new_logs),
    }, ensure_ascii=False, indent=2))
    con.close()
    if not stable:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
