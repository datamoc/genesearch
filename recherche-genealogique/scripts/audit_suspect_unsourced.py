#!/usr/bin/env python3
"""Audit des relations parentales non sourcées dans l'ascendance d'une racine.

Signale :
  1) les écarts d'âge impossibles/extrêmes et naissances post-mortem ;
  2) les sauts géographiques (dernier segment du lieu différent) ;
  3) les titres/particules souverains isolés sans source.

Usage :
  python audit_suspect_unsourced.py [--base arbre.db] [--root ID] [--limit 40]
"""
import argparse
import re
import sqlite3
import sys
from collections import defaultdict, deque
from pathlib import Path

TITLE_RE = re.compile(
    r"\b(ROI|REINE|KING|QUEEN|PRINCE|PRINCESSE|DUC|DUCHESSE|DUKE|COMTE|COMTESSE|COUNT|MARQUIS|VICOMTE|BARON|EMP[EÉ]REUR)\b"
)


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
    p.add_argument("--limit", type=int, default=40)
    o = p.parse_args(argv)

    con = sqlite3.connect(f"{o.base.resolve().as_uri()}?mode=ro", uri=True)
    cur = con.cursor()
    root = resolve_root(cur, o.root)

    ev_rels = {r[0] for r in cur.execute("SELECT DISTINCT relation_id FROM evidence WHERE relation_id IS NOT NULL")}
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

    def get_ev(pid, kinds):
        for k in kinds:
            row = cur.execute(
                "SELECT date, place FROM events WHERE person_id=? AND kind=? "
                "ORDER BY CASE WHEN date IS NOT NULL THEN 0 ELSE 1 END LIMIT 1",
                (pid, k),
            ).fetchone()
            if row:
                return row[0] or "", row[1] or ""
        return "", ""

    def extract_year(dt):
        if not dt:
            return None
        m = re.search(r"\b(\d{3,4})\b", dt)
        return int(m.group(1)) if m else None

    def is_approx(dt):
        u = (dt or "").upper()
        return any(tok in u for tok in ("ABT", "BEF", "AFT", "EST", "BET", "VERS", "CA", "CIRCA"))

    def is_aft(dt):
        u = (dt or "").upper()
        return bool(re.search(r"\b(AFT|APR[ÈE]S)\b", u))

    age_issues, geo_issues, title_issues = [], [], []
    for child_id in gen:
        cname, _ = cur.execute("SELECT full_name, sex FROM persons WHERE id=?", (child_id,)).fetchone()
        cbd, cbp = get_ev(child_id, ("naissance", "baptême"))
        _, cdp = get_ev(child_id, ("décès", "inhumation"))
        cby = extract_year(cbd)
        ccountry = (cbp or cdp).split(",")[-1].strip().upper() if (cbp or cdp).strip() else ""

        for par_id, rid in parents_of.get(child_id, []):
            if rid in ev_rels:
                continue
            pname, psex = cur.execute("SELECT full_name, sex FROM persons WHERE id=?", (par_id,)).fetchone()
            pbd, pbp = get_ev(par_id, ("naissance", "baptême"))
            pdd, pdp = get_ev(par_id, ("décès", "inhumation"))
            pby, pdy = extract_year(pbd), extract_year(pdd)
            pcountry = (pbp or pdp).split(",")[-1].strip().upper() if (pbp or pdp).strip() else ""

            if cby and pby:
                diff = cby - pby
                if diff < 14 or (psex == "F" and diff > 55) or (psex == "M" and diff > 75):
                    age_issues.append((diff, rid, par_id, pname, psex, pbd, child_id, cname, cbd, "AGE_GAP"))
            if cby and pdy and not is_aft(pdd) and not is_approx(pdd) and not is_approx(cbd):
                if (psex == "F" and cby > pdy) or (psex == "M" and cby > pdy + 1):
                    age_issues.append((cby - pdy, rid, par_id, pname, psex, f"†{pdd}", child_id, cname, cbd, "POST_MORTEM"))
            if pcountry and ccountry and pcountry != ccountry:
                geo_issues.append((rid, par_id, pname, pbp or pdp, child_id, cname, cbp or cdp))
            if TITLE_RE.search(pname.upper()) and not parents_of.get(par_id):
                title_issues.append((rid, par_id, pname, pbd or pdd, pbp or pdp, child_id, cname))

    print(f"=== 1. Anomalies d'âge / post-mortem sans source : {len(age_issues)} ===")
    for x in sorted(age_issues, key=lambda t: (t[9], t[0]))[:o.limit]:
        print(f"  [{x[9]}] diff={x[0]:+3d} | rel#{x[1]} #{x[2]} {x[3]} ({x[4]}, {x[5]}) -> #{x[6]} {x[7]} ({x[8]})")

    print(f"\n=== 2. Sauts de pays sans source : {len(geo_issues)} ===")
    for x in geo_issues[:o.limit]:
        print(f"  rel#{x[0]} | #{x[1]} {x[2]} [{x[3][:30]}] -> #{x[4]} {x[5]} [{x[6][:30]}]")

    print(f"\n=== 3. Feuilles titrées sans source : {len(title_issues)} ===")
    for x in title_issues[:o.limit]:
        print(f"  rel#{x[0]} | #{x[1]} {x[2]} ({x[3]}) [{x[4][:25]}] -> #{x[5]} {x[6]}")

    con.close()
    return 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main())
