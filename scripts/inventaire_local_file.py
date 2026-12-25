"""Inventaire des valeurs local_file de la base (lecture seule).

Usage : python scripts/inventaire_local_file.py BASE.db
Imprime les préfixes de chemins et les valeurs distinctes par préfixe.
Préfixes attendus après la migration du 2026-12-25 :
  travail/sources/, tmp/cache_web/, travail/2026-12-23_annesso/,
  travail/2026-12-24_storyboard_thais/.
"""
import sqlite3
import sys
from collections import Counter

PREFIXES_ATTENDUS = (
    "travail/sources/",
    "tmp/cache_web/",
    "travail/2026-12-23_annesso/",
    "travail/2026-12-24_storyboard_thais/",
)


def main():
    conn = sqlite3.connect(f"file:{sys.argv[1]}?mode=ro", uri=True)
    rows = conn.execute(
        "SELECT DISTINCT local_file FROM sources WHERE coalesce(local_file,'')<>''"
    ).fetchall()
    print("valeurs distinctes:", len(rows))
    prefixes = Counter()
    autres = set()
    for (lf,) in rows:
        for part in lf.split(";"):
            part = part.strip()
            if not part:
                continue
            p = part.replace("\\", "/")
            for prefixe in PREFIXES_ATTENDUS:
                if p.startswith(prefixe):
                    prefixes[prefixe] += 1
                    break
            else:
                prefixes["AUTRE: " + p[:60]] += 1
                autres.add(part)
    for cle, nombre in prefixes.most_common(20):
        print(nombre, cle)
    if autres:
        print("--- valeurs hors préfixes attendus ---")
        for a in sorted(autres):
            print(repr(a))
    return 0


if __name__ == "__main__":
    sys.exit(main())
