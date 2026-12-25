#!/usr/bin/env python3
"""Résume la structure des alertes d'un contrôle sans afficher de données sensibles."""
import collections
import json
import sys


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: inspecter_structure_controle.py RAPPORT.json")
    with open(sys.argv[1], encoding="utf-8") as handle:
        report = json.load(handle)
    counts = collections.Counter()
    missing = collections.Counter()
    key_sets = collections.defaultdict(set)
    for row in report.get("issues", []):
        kind = row.get("type", "<sans type>")
        counts[kind] += 1
        if "id" not in row:
            missing[kind] += 1
            key_sets[kind].add(tuple(sorted(row)))
    result = {
        "total_declare": report.get("total"),
        "issues_lues": sum(counts.values()),
        "counts_par_type": dict(sorted(counts.items())),
        "sans_id_par_type": dict(sorted(missing.items())),
        "cles_des_lignes_sans_id": {
            kind: [list(keys) for keys in sorted(sets)]
            for kind, sets in sorted(key_sets.items())
        },
    }
    print(json.dumps(result, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
