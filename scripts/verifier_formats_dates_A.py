"""Vérifie le parseur sur les formats publics inventoriés, sans accès SQLite.

Usage : PYTHONIOENCODING=utf-8 python verifier_formats_dates_A.py formats.json
Le JSON d'entrée doit venir d'inspecter_formats_dates_A.py et ne contient pas de noms.
"""
import json
import sys

from plus_ancien_ancetre_A import date_info, rankable


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: python verifier_formats_dates_A.py formats.json")
    with open(sys.argv[1], encoding="utf-8") as handle:
        inventory = json.load(handle)
    checked = 0
    rankable_count = 0
    expected_exclusions = []
    failures = []
    for item in inventory["date_patterns"]:
        for raw in item["examples"]:
            checked += 1
            info = date_info(raw)
            if rankable(info):
                rankable_count += 1
                continue
            result = {
                "pattern": item["pattern"],
                "raw": raw,
                "ambiguity": info.get("ambiguity") if info else None,
                "years": info.get("years") if info else None,
            }
            if info and info.get("ambiguity") == "range_reverse":
                expected_exclusions.append(result)
            else:
                failures.append(result)
    print(json.dumps({
        "checked": checked,
        "rankable": rankable_count,
        "expected_exclusions": expected_exclusions,
        "failures": failures,
        "failure_count": len(failures),
    }, ensure_ascii=False, indent=2))
    if failures:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
