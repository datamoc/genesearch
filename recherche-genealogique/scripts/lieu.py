#!/usr/bin/env python3
"""Liste les faits des ancêtres d'une racine filtrés par lieu et période optionnelle.

Usage :
  python lieu.py MOTIF [AN_DEBUT AN_FIN] [--base arbre.db] [--root ID]
"""
import argparse
import re
import sqlite3
import sys
from collections import defaultdict
from pathlib import Path


def resolve_root(cur, root_arg):
    if root_arg is not None:
        return root_arg
    row = cur.execute("SELECT valeur FROM parametres WHERE cle='racine_person_id'").fetchone()
    if row and str(row[0]).isdigit():
        return int(row[0])
    row = cur.execute("SELECT id FROM persons ORDER BY id LIMIT 1").fetchone()
    if not row:
        raise ValueError("La base ne contient aucune personne.")
    return row[0]


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("motif", help="Motif recherché dans le lieu (insensible à la casse)")
    p.add_argument("an1", nargs="?", type=int, default=0)
    p.add_argument("an2", nargs="?", type=int, default=3000)
    p.add_argument("--base", type=Path, default=Path("arbre.db"))
    p.add_argument("--root", type=int, default=None)
    o = p.parse_args(argv)

    con = sqlite3.connect(f"{o.base.resolve().as_uri()}?mode=ro", uri=True)
    cur = con.cursor()
    root = resolve_root(cur, o.root)

    parents_of = defaultdict(list)
    for a, b in cur.execute("SELECT person_a, person_b FROM relations WHERE kind='parent'"):
        parents_of[b].append(a)
    anc = {root}
    stack = [root]
    while stack:
        for par in parents_of.get(stack.pop(), []):
            if par not in anc:
                anc.add(par)
                stack.append(par)

    for date, kind, pid, name, place, certs in cur.execute(
        "SELECT e.date, e.kind, p.id, p.full_name, e.place, "
        "(SELECT group_concat(certainty, '') FROM evidence WHERE event_id=e.id) "
        "FROM events e JOIN persons p ON p.id=e.person_id "
        "WHERE e.place LIKE ? ORDER BY p.id",
        (f"%{o.motif}%",),
    ):
        years = re.findall(r"\d{4}", date or "")
        if pid in anc and years and o.an1 <= int(years[-1]) <= o.an2:
            print(f"#{pid} {name} | {kind} | {date} | [{certs or '—'}] | {(place or '')[:50]}")

    con.close()
    return 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main())
