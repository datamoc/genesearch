#!/usr/bin/env python3
"""Vérifie qu'un export GEDCOM masqué ne contient aucun nom de personne vivante.

Usage : python verifier_masquage_gedcom.py <base.db> <export_masque.ged>
"""
import re
import sys
from datetime import date
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from analyse_arbre import Tree  # noqa: E402
from rapport_preuves import fold, living_people, name_pattern  # noqa: E402


def main(argv=None) -> int:
    args = sys.argv[1:] if argv is None else argv
    if len(args) < 2:
        print(__doc__.strip(), file=sys.stderr)
        return 1
    db_path, ged_path = Path(args[0]), Path(args[1])
    tree = Tree(str(db_path))
    vivants = living_people(tree, date.today().year)
    pattern = name_pattern(tree, vivants)
    print(f"Personnes probablement vivantes : {len(vivants)}")

    ged = ged_path.read_text(encoding="utf-8")
    plumes = [m.group(0) for m in pattern.finditer(fold(ged))] if pattern else []
    print(f"Occurrences de noms de vivants dans le GEDCOM : {len(plumes)}")
    for p in sorted(set(plumes))[:20]:
        print("  FUITE :", p)

    records = re.split(r"(?m)^0 ", ged)
    masques = [
        r for r in records
        if r.startswith("@") and "INDI" in r.splitlines()[0]
        and ("Vivant /Privé/" in r or "Living /Private/" in r)
    ]
    bad = [
        r.splitlines()[0] for r in masques
        if any(
            l.startswith(("1 BIRT", "1 DEAT", "2 DATE", "2 PLAC", "1 FAMS", "1 FAMC", "1 SEX"))
            for l in r.splitlines()[1:]
        )
    ]
    print(f"Notices INDI masquées : {len(masques)} ; avec fuite de données : {len(bad)}")
    for b in bad[:10]:
        print("  FUITE :", b)
    ok = not plumes and not bad
    print("OK" if ok else "ECHEC")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main())
