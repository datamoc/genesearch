"""Inventaire des marqueurs d'arbitrage dans les notes de preuves (lecture seule).

Usage : python inventaire_marqueurs.py BASE.db
Imprime les IDs, la certitude et le marqueur cite, sans autre contenu sensible.
"""
import re
import sqlite3
import sys

BARRE = re.compile(
    r"\[(?:RÉFUTÉ|REFUTÉ|CORRIGÉ|CORRIGE|COMPATIBLE)\s*/\s*"
    r"(?:RÉFUTÉ|REFUTÉ|CORRIGÉ|CORRIGE)[^\]]*\]", re.IGNORECASE)
LIBRE = re.compile(r"\[RÉFUTÉ par l'acte", re.IGNORECASE)


def main():
    conn = sqlite3.connect(f"file:{sys.argv[1]}?mode=ro", uri=True)
    rows = conn.execute(
        "SELECT id, certainty, notes FROM evidence WHERE notes IS NOT NULL").fetchall()
    barre = [(i, cert, BARRE.search(n).group(0)) for i, cert, n in rows
             if n and BARRE.search(n)]
    print("marqueurs a barre oblique :", len(barre))
    for i, cert, m in barre:
        print(i, cert, "|", m[:90])
    libres = [(i, cert) for i, cert, n in rows if n and LIBRE.search(n)]
    print("formes libres [REFUTE par l'acte...] :", len(libres),
          [i for i, _ in libres])
    return 0


if __name__ == "__main__":
    sys.exit(main())
