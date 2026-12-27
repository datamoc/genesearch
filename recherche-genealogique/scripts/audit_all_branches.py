#!/usr/bin/env python3
"""Cartographie des fins de lignées (ancêtres sans parents connus) d'une racine.

Classe les feuilles par ancienneté et regroupe par grande région / pays.

Usage :
  python audit_all_branches.py [--base arbre.db] [--root ID] [--limit 50]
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
    p.add_argument("--limit", type=int, default=50)
    o = p.parse_args(argv)

    con = sqlite3.connect(f"{o.base.resolve().as_uri()}?mode=ro", uri=True)
    cur = con.cursor()
    root = resolve_root(cur, o.root)

    parents_of = defaultdict(list)
    for rid, pa, pb in cur.execute("SELECT id, person_a, person_b FROM relations WHERE kind='parent'"):
        parents_of[pb].append((pa, rid))

    rel_cert = {}
    rank = {"A": 4, "B": 3, "B-": 2, "C": 1}
    for rid, cert in cur.execute("SELECT relation_id, certainty FROM evidence WHERE relation_id IS NOT NULL"):
        if rid not in rel_cert or rank.get(cert, 0) > rank.get(rel_cert[rid], 0):
            rel_cert[rid] = cert

    gen = {root: 0}
    child_of = {}
    q = deque([root])
    while q:
        node = q.popleft()
        for par, rid in parents_of.get(node, []):
            if par not in gen:
                gen[par] = gen[node] + 1
                child_of[par] = (node, rid)
                q.append(par)

    def get_year(pid, kinds):
        for k in kinds:
            row = cur.execute(
                "SELECT date, place FROM events WHERE person_id=? AND kind=? AND date IS NOT NULL LIMIT 1",
                (pid, k),
            ).fetchone()
            if row and row[0]:
                m = re.search(r"\b(\d{3,4})\b", row[0])
                if m:
                    return int(m.group(1)), row[0], row[1] or ""
        return None, "", ""

    leaves = []
    for pid, g in gen.items():
        if not parents_of.get(pid):
            name = cur.execute("SELECT full_name FROM persons WHERE id=?", (pid,)).fetchone()[0]
            by, bd, bp = get_year(pid, ("naissance", "baptême"))
            dy, dd, dp = get_year(pid, ("décès", "inhumation"))
            place = bp or dp
            _, rid = child_of.get(pid, (None, None))
            cert = rel_cert.get(rid, "—") if rid else "—"
            sort_yr = by if by else (dy - 40 if dy else 9999)
            leaves.append((sort_yr, g, pid, name, bd or (f"†{dd}" if dd else "?"), place, cert))

    leaves.sort(key=lambda x: (x[0], -x[1], x[2]))
    print(f"Racine : #{root} | {len(gen)} ancêtres accessibles | génération max : G{max(gen.values())}")
    print(f"Feuilles (sans parents) : {len(leaves)}")

    print(f"\n=== Top {o.limit} des feuilles les plus anciennes ===")
    for yr, g, pid, name, dt, place, cert in leaves[:o.limit]:
        print(f"  G{g:02d} | {yr if yr < 9999 else '????'} | #{pid:4d} | {name:38s} | {dt:16s} | [{cert:2s}] | {place[:40]}")

    reg_counts = defaultdict(int)
    reg_oldest = {}
    for yr, g, pid, name, dt, place, cert in leaves:
        country = place.split(",")[-1].strip() if place.strip() else "Lieu inconnu"
        reg_counts[country] += 1
        if country not in reg_oldest or yr < reg_oldest[country][0]:
            reg_oldest[country] = (yr, pid, name, cert)

    print("\n=== Feuilles par zone (dernier segment du lieu) ===")
    for reg, cnt in sorted(reg_counts.items(), key=lambda x: -x[1])[:20]:
        oy, op, on, oc = reg_oldest[reg]
        print(f"  {reg:28s}: {cnt:4d} feuilles | + ancienne : {oy if oy < 9999 else '????'} #{op} {on} [{oc}]")

    con.close()
    return 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main())
