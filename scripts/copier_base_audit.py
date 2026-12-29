"""Copie de cohérence (backup SQLite) d'arbre.db pour les contrôles longs.

Usage : python copiér_base_audit.py <base.db> <copie.db>
Lecture seule sur la source ; la copie reçoit un backup SQLite complet.
Empreintes SHA-256 imprimées pour la source et la copie.
"""
from hash_utils import sha256
import sqlite3
import sys


def main():
    if len(sys.argv) != 3:
        print(__doc__)
        return 2
    source, copie = sys.argv[1], sys.argv[2]
    src = sqlite3.connect(f"file:{source}?mode=ro", uri=True)
    dst = sqlite3.connect(copie)
    with dst:
        src.backup(dst)
    integrite = dst.execute("PRAGMA integrity_check").fetchone()[0]
    dst.close()
    src.close()
    print("integrite copie :", integrite)
    print("sha256 source  :", sha256(source))
    print("sha256 copie   :", sha256(copie))
    return 0


if __name__ == "__main__":
    sys.exit(main())
