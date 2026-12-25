"""Compte les marqueurs RÉFUTÉ/DOUTEUX dans les preuves A, en lecture seule.

Seuls des comptages et identifiants techniques sont produits, sans noms ni notes.
Usage : PYTHONIOENCODING=utf-8 python inspecter_marqueurs_preuves_A.py arbre.db
"""
import json
import sqlite3
import sys
from pathlib import Path

from plus_ancien_ancetre_A import flagged


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: python inspecter_marqueurs_preuves_A.py arbre.db")
    path = Path(sys.argv[1]).resolve()
    connection = sqlite3.connect(f"file:{path.as_posix()}?mode=ro", uri=True)
    try:
        connection.execute("PRAGMA query_only=ON")
        connection.execute("BEGIN")
        categories = {"claim_only": [], "notes_only": [], "both": []}
        for evidence_id, claim, notes in connection.execute(
            "SELECT id, claim, notes FROM evidence WHERE upper(trim(certainty)) = 'A' ORDER BY id"
        ):
            in_claim = flagged(claim)
            in_notes = flagged(notes)
            if in_claim and in_notes:
                categories["both"].append(evidence_id)
            elif in_claim:
                categories["claim_only"].append(evidence_id)
            elif in_notes:
                categories["notes_only"].append(evidence_id)
        print(json.dumps({
            "db": str(path),
            "counts": {key: len(value) for key, value in categories.items()},
            "evidence_ids": categories,
        }, ensure_ascii=False, indent=2))
        connection.rollback()
    finally:
        connection.close()


if __name__ == "__main__":
    main()
