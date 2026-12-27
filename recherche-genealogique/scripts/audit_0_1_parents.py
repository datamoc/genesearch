#!/usr/bin/env python3
"""Inventaire des ancêtres accessibles avec 0 ou 1 parent connu dans arbre.db.

Usage :
  python audit_0_1_parents.py [--base arbre.db] [--root ID] [--limit 60]
"""
import argparse
import re
import sqlite3
import sys
from collections import defaultdict, deque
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
    p.add_argument("--base", type=Path, default=Path("arbre.db"))
    p.add_argument("--root", type=int, default=None)
    p.add_argument("--limit", type=int, default=60)
    o = p.parse_args(argv)

    con = sqlite3.connect(f"{o.base.resolve().as_uri()}?mode=ro", uri=True)
    cur = con.cursor()
    root = resolve_root(cur, o.root)

    parents_of = defaultdict(list)
    for rid, pa, pb in cur.execute("SELECT id, person_a, person_b FROM relations WHERE kind='parent'"):
        parents_of[pb].append((pa, rid))

    gen = {root: 0}
    q = deque([root])
    while q:
        node = q.popleft()
        for par, _ in parents_of.get(node, []):
            if par not in gen:
                gen[par] = gen[node] + 1
                q.append(par)

    def info(pid):
        name, sex = cur.execute("SELECT full_name, sex FROM persons WHERE id=?", (pid,)).fetchone()
        b = cur.execute("SELECT date, place FROM events WHERE person_id=? AND kind IN ('naissance','baptême') LIMIT 1", (pid,)).fetchone()
        d = cur.execute("SELECT date, place FROM events WHERE person_id=? AND kind IN ('décès','inhumation') LIMIT 1", (pid,)).fetchone()
        bd = b[0] if b and b[0] else ""
        bp = b[1] if b and b[1] else ""
        dd = d[0] if d and d[0] else ""
        dp = d[1] if d and d[1] else ""
        m = re.search(r"\b(\d{3,4})\b", bd or dd)
        yr = int(m.group(1)) if m else 9999
        return name, sex or "?", bd, dd, bp or dp, yr

    one_parent = []
    zero_parent = []
    for pid, g in gen.items():
        ps = parents_of.get(pid, [])
        if len(ps) == 1:
            known = cur.execute("SELECT full_name, sex FROM persons WHERE id=?", (ps[0][0],)).fetchone()
            name, sex, bd, dd, place, yr = info(pid)
            one_parent.append((yr, g, pid, name, bd or dd, place, ps[0][0], known[0], known[1] or "?"))
        elif len(ps) == 0:
            name, sex, bd, dd, place, yr = info(pid)
            zero_parent.append((yr, g, pid, name, bd or dd, place))

    one_parent.sort()
    zero_parent.sort()

    print(f"Racine : #{root} | ancêtres accessibles : {len(gen)}")
    print(f"Avec 1 parent connu : {len(one_parent)} | Sans aucun parent : {len(zero_parent)}")

    print(f"\n=== Ancêtres avec 1 seul parent connu (top {o.limit}) ===")
    for yr, g, pid, name, dt, place, kpid, kname, ksex in one_parent[:o.limit]:
        print(f"  G{g:02d} | {yr if yr < 9999 else '????'} | #{pid:4d} {name:38s} | {dt:14s} | connu #{kpid} ({ksex}) {kname:25s} | {place[:30]}")

    print(f"\n=== Fins de lignée (0 parent, top {o.limit}, les plus anciennes) ===")
    for yr, g, pid, name, dt, place in zero_parent[:o.limit]:
        print(f"  G{g:02d} | {yr if yr < 9999 else '????'} | #{pid:4d} {name:40s} | {dt:14s} | {place[:35]}")

    con.close()
    return 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main())
