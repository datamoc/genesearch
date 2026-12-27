#!/usr/bin/env python3
"""Couverture par génération Sosa d'une base SQLite et liste des manques initiaux.

Affiche pour chaque génération G0..Gn : nombre théorique (2^g), places remplies,
manquants, personnes uniques (implexes), taux de complétude, et la liste exacte
des personnes de la génération précédente dont un ou deux parents manquent.

Usage :
  python generations.py [--base arbre.db] [--root ID] [--max-gen 14]
"""
import argparse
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


def analyse_generations(db_path: Path, root_id=None, max_gen: int = 14):
    con = sqlite3.connect(f"{db_path.resolve().as_uri()}?mode=ro", uri=True)
    cur = con.cursor()
    root_id = resolve_root(cur, root_id)
    root_row = cur.execute("SELECT full_name FROM persons WHERE id=?", (root_id,)).fetchone()
    if not root_row:
        con.close()
        raise ValueError(f"Personne #{root_id} absente de la base.")
    root_name = root_row[0]

    sex_of = {pid: (s or "").strip().upper() for pid, s in cur.execute("SELECT id, sex FROM persons")}
    name_of = {pid: n for pid, n in cur.execute("SELECT id, full_name FROM persons")}
    parents_of = defaultdict(list)
    for pa, pb in cur.execute("SELECT person_a, person_b FROM relations WHERE kind='parent'"):
        if pa in name_of and pb in name_of and pa not in parents_of[pb]:
            parents_of[pb].append(pa)

    rows = []
    highest_full = 0
    first_incomplete_gen = None
    missing_from_prev = []

    cur_level = [(1, root_id)]
    for g in range(0, max_gen + 1):
        theo = 2 ** g
        found_slots = len(cur_level)
        unique_ids = len({pid for _, pid in cur_level})
        missing = theo - found_slots
        pct = 100.0 * found_slots / theo
        rows.append((g, theo, found_slots, missing, unique_ids, pct))
        if missing == 0:
            highest_full = g

        next_level = []
        gaps = []
        for sosa, pid in cur_level:
            ps = sorted(
                parents_of.get(pid, []),
                key=lambda x: 0 if sex_of.get(x) == "M" else (2 if sex_of.get(x) == "F" else 1),
            )
            if len(ps) < 2:
                if len(ps) == 0:
                    miss = ["père", "mère"]
                elif sex_of.get(ps[0]) == "M":
                    miss = ["mère"]
                elif sex_of.get(ps[0]) == "F":
                    miss = ["père"]
                else:
                    miss = ["1 parent"]
                b = cur.execute(
                    "SELECT date, place FROM events WHERE person_id=? AND kind IN ('naissance','baptême') AND date IS NOT NULL LIMIT 1",
                    (pid,),
                ).fetchone()
                gaps.append((sosa, pid, name_of.get(pid, "?"), miss, b))
            for i, p in enumerate(ps[:2]):
                next_level.append((sosa * 2 + i, p))

        if first_incomplete_gen is None and gaps:
            first_incomplete_gen = g + 1
            missing_from_prev = gaps

        if not next_level:
            break
        cur_level = next_level

    con.close()
    return {
        "root_id": root_id,
        "root_name": root_name,
        "rows": rows,
        "highest_full": highest_full,
        "first_incomplete_gen": first_incomplete_gen,
        "missing": missing_from_prev,
    }


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--base", type=Path, default=Path("arbre.db"))
    p.add_argument("--root", type=int, default=None)
    p.add_argument("--max-gen", type=int, default=14)
    p.add_argument("--limit", type=int, default=30)
    o = p.parse_args(argv)

    res = analyse_generations(o.base, o.root, o.max_gen)
    print(f"Racine : #{res['root_id']} {res['root_name']}")
    print(f"{'Gén':<5} {'Théorique':>10} {'Slots OK':>10} {'Manquants':>10} {'Uniques':>10} {'Taux':>8}")
    for g, theo, found, miss, uniq, pct in res["rows"]:
        print(f"G{g:<4} {theo:>10} {found:>10} {miss:>10} {uniq:>10} {pct:>7.1f}%")
    hf = res["highest_full"]
    print(f"\nGénération complète (0 manque) la plus élevée : G{hf} ({2**hf}/{2**hf})")
    if res["first_incomplete_gen"] is not None:
        print(f"\nManques dès G{res['first_incomplete_gen']} ({len(res['missing'])} personne(s) de G{res['first_incomplete_gen']-1} à compléter) :")
        for sosa, pid, nm, miss, b in res["missing"][:o.limit]:
            info = f" | naiss={b[0]}" + (f" ({b[1]})" if b[1] else "") if b else ""
            print(f"  Sosa {sosa} (#{pid} {nm}){info} : manque {', '.join(miss)}")
        if len(res["missing"]) > o.limit:
            print(f"  … et {len(res['missing']) - o.limit} autres (voir --limit).")
    return 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main())
