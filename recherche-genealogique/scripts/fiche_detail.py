#!/usr/bin/env python3
"""Fiche détaillée d'une ou plusieurs personnes en lecture seule (événements, preuves, proches).

Usage :
  python fiche_detail.py ID [ID...] [--base arbre.db]
"""
import argparse
import sqlite3
import sys
from pathlib import Path


def show(cur, pid: int) -> None:
    row = cur.execute("SELECT full_name, sex, notes FROM persons WHERE id=?", (pid,)).fetchone()
    if not row:
        print(f"#{pid} (introuvable)")
        return
    name, sex, notes = row
    print(f"#{pid} {name} [{sex or '?'}]")
    if notes:
        print(f"  Notes : {notes[:300]}")
    for eid, kind, date, place, proofs in cur.execute(
        "SELECT e.id, kind, date, place, "
        "(SELECT group_concat(certainty || ':' || substr(coalesce(s.local_file, s.label), 1, 90), ' ; ') "
        "FROM evidence v LEFT JOIN sources s ON s.id=v.source_id WHERE v.event_id=e.id) "
        "FROM events e WHERE person_id=?",
        (pid,),
    ):
        print(f"  E#{eid} {kind} | {date or '?'} | {place or '?'} | {proofs or 'sans preuve'}")
    for kind, other, oname in cur.execute(
        "SELECT kind, p.id, p.full_name FROM relations r JOIN persons p ON p.id=r.person_b WHERE person_a=? "
        "UNION "
        "SELECT kind || ' de', p.id, p.full_name FROM relations r JOIN persons p ON p.id=r.person_a WHERE person_b=?",
        (pid, pid),
    ):
        summary = cur.execute(
            "SELECT group_concat(kind || ' ' || coalesce(date, '?') || ' ' || substr(coalesce(place, ''), 1, 25), ' / ') "
            "FROM events WHERE person_id=?",
            (other,),
        ).fetchone()[0]
        print(f"  {kind:12s} #{other} {oname} | {summary or ''}")


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("ids", nargs="+", type=int)
    p.add_argument("--base", type=Path, default=Path("arbre.db"))
    o = p.parse_args(argv)

    con = sqlite3.connect(f"{o.base.resolve().as_uri()}?mode=ro", uri=True)
    cur = con.cursor()
    for pid in o.ids:
        show(cur, pid)
    con.close()
    return 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main())
