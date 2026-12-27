#!/usr/bin/env python3
"""Audit des maillons porteurs (goulots d'étranglement) et des dates impossibles dans arbre.db.

Inspiré de paper-trail/scripts/audit.py (@nachoiacovino) :
pour chaque lien parent -> enfant dans l'ascendance d'une personne racine, compte
combien d'ancêtres dépendent de ce lien et signale les maillons sans preuve de niveau A
(en commençant par les générations les plus proches).

Usage :
  python audit_goulots.py [--base arbre.db] [--root 6] [--limit 30] [--json]
"""
import argparse
import json
import re
import sqlite3
import sys
from collections import defaultdict, deque
from pathlib import Path

YEAR_RE = re.compile(r"\b(\d{4})\b")
APPROX_RE = re.compile(r"\b(ABT|EST|CAL|BEF|AFT|BET|FROM|TO|VERS|AVANT|APR[ÈE]S)\b", re.IGNORECASE)
CERT_ORDER = {"A": 3, "B": 2, "C": 1}


def parse_year(text):
    if not text:
        return None
    m = YEAR_RE.search(text)
    if not m:
        return None
    upper = text.upper()
    qual = "exact"
    if re.search(r"\b(AFT|APR[ÈE]S)\b", upper):
        qual = "aft"
    elif re.search(r"\b(BEF|AVANT)\b", upper):
        qual = "bef"
    elif APPROX_RE.search(text):
        qual = "approx"
    return int(m.group(1)), qual != "exact", qual


def load_db(db_path: Path):
    con = sqlite3.connect(f"{db_path.resolve().as_uri()}?mode=ro", uri=True)
    persons = {}
    for pid, name, sex in con.execute("SELECT id, full_name, sex FROM persons"):
        persons[pid] = {"id": pid, "name": name, "sex": sex or "", "birth": None, "death": None}

    for pid, kind, date in con.execute(
        "SELECT person_id, kind, date FROM events WHERE kind IN ('naissance','baptême','décès','inhumation') AND date IS NOT NULL"
    ):
        if pid not in persons:
            continue
        parsed = parse_year(date)
        if not parsed:
            continue
        if kind in ("naissance", "baptême") and (persons[pid]["birth"] is None or kind == "naissance"):
            persons[pid]["birth"] = parsed
        elif kind in ("décès", "inhumation") and (persons[pid]["death"] is None or kind == "décès"):
            persons[pid]["death"] = parsed

    # Best certainty per relation_id
    rel_cert = {}
    for rid, cert in con.execute("SELECT relation_id, certainty FROM evidence WHERE relation_id IS NOT NULL"):
        if rid not in rel_cert or CERT_ORDER.get(cert, 0) > CERT_ORDER.get(rel_cert[rid], 0):
            rel_cert[rid] = cert

    # Also collect best certainty for birth/baptism events (useful indicator when relation_id is unlinked)
    birth_cert = {}
    for pid, cert in con.execute(
        "SELECT e.person_id, ev.certainty FROM events e JOIN evidence ev ON ev.event_id = e.id "
        "WHERE e.kind IN ('naissance','baptême')"
    ):
        if pid not in birth_cert or CERT_ORDER.get(cert, 0) > CERT_ORDER.get(birth_cert[pid], 0):
            birth_cert[pid] = cert

    parents_of = defaultdict(list)
    for rid, pa, pb in con.execute("SELECT id, person_a, person_b FROM relations WHERE kind='parent'"):
        if pa in persons and pb in persons:
            parents_of[pb].append((pa, rid))

    con.close()
    return persons, parents_of, rel_cert, birth_cert


def audit(persons, parents_of, rel_cert, birth_cert, root: int):
    if root not in persons:
        raise ValueError(f"Personne #{root} absente de la base.")

    gen = {root: 0}
    queue = deque([root])
    links = []
    seen_edges = set()

    while queue:
        child = queue.popleft()
        for par, rid in parents_of.get(child, ()):
            edge = (child, par)
            if edge in seen_edges:
                continue
            seen_edges.add(edge)
            links.append((gen[child], child, par, rid))
            if par not in gen:
                gen[par] = gen[child] + 1
                queue.append(par)

    up = defaultdict(set)
    for _, child, par, _ in links:
        up[child].add(par)

    memo_behind = {}

    def behind_count(pid):
        if pid in memo_behind:
            return memo_behind[pid]
        seen = set()
        stack = [pid]
        while stack:
            x = stack.pop()
            if x not in seen:
                seen.add(x)
                stack.extend(up.get(x, ()))
        memo_behind[pid] = len(seen)
        return memo_behind[pid]

    anomalies = []
    for pid in gen:
        b = persons[pid]["birth"]
        d = persons[pid]["death"]
        if b and d:
            slack = 3 if (b[1] or d[1]) else 0
            if d[0] < b[0] - slack:
                anomalies.append(f"#{pid} {persons[pid]['name']} : décès {d[0]} avant naissance {b[0]}")
            elif d[0] - b[0] > 110:
                anomalies.append(f"#{pid} {persons[pid]['name']} : durée de vie {d[0] - b[0]} ans ({b[0]}-{d[0]})")

    weak = []
    for g, child, par, rid in links:
        cb = persons[child]["birth"]
        pb = persons[par]["birth"]
        pd = persons[par]["death"]
        is_mother = persons[par]["sex"] == "F"
        if cb and pb:
            age = cb[0] - pb[0]
            slack = 5 if (cb[1] or pb[1]) else 0
            if age < 12 - slack or age > (55 if is_mother else 90) + slack:
                anomalies.append(
                    f"#{par} {persons[par]['name']} avait {age} ans à la naissance de #{child} {persons[child]['name']}"
                )
        if cb and pd and pd[2] != "aft":
            slack = 3 if (cb[1] or pd[1]) else 0
            if cb[0] > pd[0] + (0 if is_mother else 1) + slack:
                anomalies.append(
                    f"#{child} {persons[child]['name']} né(e) {cb[0]} après le décès de #{par} {persons[par]['name']} ({pd[0]})"
                )

        cert = rel_cert.get(rid)
        if cert != "A":
            weak.append({
                "gen_from": g,
                "gen_to": g + 1,
                "child_id": child,
                "child": persons[child]["name"],
                "parent_id": par,
                "parent": persons[par]["name"],
                "relation_id": rid,
                "relation_cert": cert or "—",
                "child_birth_cert": birth_cert.get(child) or "—",
                "ancestors_behind": behind_count(par),
            })

    weak.sort(key=lambda w: (w["gen_from"], -w["ancestors_behind"]))
    return {
        "root": root,
        "root_name": persons[root]["name"],
        "ancestors": len(gen) - 1,
        "parent_links": len(links),
        "weak_links_not_A": len(weak),
        "anomalies": anomalies,
        "top_weak_links": weak,
    }


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--base", type=Path, default=Path("arbre.db"))
    p.add_argument("--root", type=int, default=6)
    p.add_argument("--limit", type=int, default=25)
    p.add_argument("--json", action="store_true")
    o = p.parse_args(argv)

    persons, parents_of, rel_cert, birth_cert = load_db(o.base)
    res = audit(persons, parents_of, rel_cert, birth_cert, o.root)

    if o.json:
        res_out = dict(res)
        res_out["top_weak_links"] = res["top_weak_links"][:o.limit]
        print(json.dumps(res_out, ensure_ascii=False, indent=2))
        return 0

    print(f"Racine : #{res['root']} {res['root_name']}")
    print(
        f"{res['ancestors']} ancêtres · {res['parent_links']} liens parent->enfant · "
        f"{res['weak_links_not_A']} sans preuve A sur la relation · {len(res['anomalies'])} alerte(s) chronologique(s)"
    )
    if res["anomalies"]:
        print("\n=== Alertes chronologiques ===")
        for a in res["anomalies"][:o.limit]:
            print("  [!] " + a)
    print(f"\n=== Maillons porteurs sans preuve A (top {o.limit}, par génération puis poids) ===")
    for w in res["top_weak_links"][:o.limit]:
        print(
            f"  G{w['gen_from']}->G{w['gen_to']} | #{w['child_id']} {w['child']} <- #{w['parent_id']} {w['parent']} "
            f"| rel={w['relation_cert']} (naiss={w['child_birth_cert']}) | {w['ancestors_behind']} ancêtre(s) derrière"
        )
    if res["weak_links_not_A"] > o.limit:
        print(f"  … et {res['weak_links_not_A'] - o.limit} autres (voir --limit).")
    return 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main())
