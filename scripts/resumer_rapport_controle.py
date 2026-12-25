"""Résume un rapport de controle_preuves.py : comptes par type, sans noms.

Usage : python resumier_rapport_controle.py RAPPORT.json
N'imprime que des comptes et des identifiants numériques de lignes.
"""
import json
import sys
from collections import Counter


def main():
    if len(sys.argv) != 2:
        print(__doc__)
        return 2
    with open(sys.argv[1], encoding="utf-8") as handle:
        rapport = json.load(handle)
    print("clés racine :", sorted(rapport.keys()))
    issues = rapport.get("issues", rapport if isinstance(rapport, list) else [])
    if isinstance(issues, dict):
        for cle, lignes in issues.items():
            print(f"{cle}: {len(lignes)}")
        return 0
    comptes = Counter(ligne.get("type", "?") for ligne in issues)
    total = 0
    for type_, nombre in sorted(comptes.items()):
        print(f"{type_}: {nombre}")
        total += nombre
    print("TOTAL:", total)
    return 0


if __name__ == "__main__":
    sys.exit(main())
