#!/usr/bin/env python3
"""Crible tous les couples de la base : parenté entre conjoints (plancher).

Pour chaque relation 'époux', calcule r = somme sur les ancêtres communs les
plus récents de c1*c2*0.5^(n1+n2) (méthode de Wright, chemins comptés), et
F_enfant = r/2. Signale les couples dont F_enfant >= seuil (défaut 1/256,
soit cousins au 3e degré ou plus proche).

Les personnes probablement vivantes sont masquées.

Usage : python criblage_consanguinite.py <base.db> [seuil]
"""
import re
import sqlite3
import sys
from collections import deque


def main(argv=None) -> int:
    args = sys.argv[1:] if argv is None else argv
    if not args:
        print(__doc__.strip(), file=sys.stderr)
        return 1
    db = args[0]
    seuil = float(args[1]) if len(args) > 1 else 1 / 256

    c = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    parents = {}
    rel_id = {}
    for rid, a, b in c.execute("SELECT id, person_a, person_b FROM relations WHERE kind='parent'"):
        parents.setdefault(b, []).append(a)
        rel_id[(a, b)] = rid
    names = dict(c.execute("SELECT id, full_name FROM persons"))
    certainty = {}
    for rid, cert in c.execute(
        "SELECT relation_id, MIN(certainty) FROM evidence WHERE relation_id IS NOT NULL GROUP BY relation_id"
    ):
        certainty[rid] = cert

    birth = {}
    death = set()
    for pid, kind, date in c.execute("SELECT person_id, kind, date FROM events"):
        if kind in ("naissance", "baptême", "birth", "baptism") and date:
            m = re.search(r"(\d{4})", date)
            if m:
                y = int(m.group(1))
                birth[pid] = min(birth.get(pid, 9999), y)
        if kind in ("décès", "inhumation", "death", "burial"):
            death.add(pid)

    def masked(pid):
        y = birth.get(pid)
        if pid in death:
            return False
        if y is not None and y < 1900:
            return False
        if y is None:
            return True
        return y >= 1900

    def label(pid):
        if masked(pid):
            return f"#{pid} (personne probablement vivante, masquée)"
        return f"#{pid} {names.get(pid, '?')}"

    def ancestors_with_paths(pid, maxgen=15):
        seen = {pid: {0: 1}}
        frontier = [(pid, 0, 1)]
        while frontier:
            p, g, n = frontier.pop()
            if g >= maxgen:
                continue
            for par in parents.get(p, []):
                ng = g + 1
                seen.setdefault(par, {})
                seen[par][ng] = seen[par].get(ng, 0) + n
                frontier.append((par, ng, n))
        return seen

    def degree_label(n1, n2):
        if n1 == 0 or n2 == 0:
            k = max(n1, n2)
            return "même personne" if k == 0 else ("parent-enfant" if k == 1 else f"ancêtre à {k} générations")
        if n1 == n2 == 1:
            return "frères/sœurs"
        if min(n1, n2) == 1:
            m = max(n1, n2)
            return "oncle/tante-neveu/nièce" if m == 2 else f"grand-oncle/tante (m={m})"
        k = min(n1, n2)
        base = {2: "cousins germains", 3: "issus de germains"}.get(k, f"cousins au {k - 1}e degré")
        return base + (f", décalés de {abs(n1 - n2)} génération(s)" if n1 != n2 else "")

    couples = []
    seen_pairs = set()
    for a, b in c.execute("SELECT person_a, person_b FROM relations WHERE kind='époux'"):
        key = (min(a, b), max(a, b))
        if key not in seen_pairs:
            seen_pairs.add(key)
            couples.append((a, b))

    print(f"{len(couples)} couples distincts analysés (seuil F >= {seuil:.6f})\n")
    results = []
    for a, b in couples:
        up_a, up_b = ancestors_with_paths(a), ancestors_with_paths(b)
        common = set(up_a) & set(up_b)
        if not common:
            continue
        above = set()
        for x in common:
            above |= (set(ancestors_with_paths(x)) - {x}) & common
        lca = common - above
        r = 0.0
        detail = []
        for x in lca:
            for n1, c1 in up_a[x].items():
                for n2, c2 in up_b[x].items():
                    contrib = c1 * c2 * 0.5 ** (n1 + n2)
                    r += contrib
                    detail.append((x, n1, n2, contrib))
        F = r / 2
        if F >= seuil:
            results.append((F, a, b, sorted(detail, key=lambda d: -d[3])))

    results.sort(key=lambda t: -t[0])
    print(f"{len(results)} couple(s) au-dessus du seuil\n")
    for F, a, b, detail in results:
        print(f"=== F_enfant = {F:.6f} ({100 * F:.4f} %) — {label(a)} × {label(b)}")
        for x, n1, n2, contrib in detail[:4]:
            print(f"    ancêtre commun {label(x)} : {n1}/{n2} gén., {degree_label(n1, n2)}, r={contrib:.6f}")
        x0 = detail[0][0]

        def shortest_certs(child, anc):
            q = deque([(child, [child])])
            while q:
                p, path = q.popleft()
                if p == anc:
                    return [certainty.get(rel_id.get((v, u)), "-") for u, v in zip(path, path[1:])]
                for par in parents.get(p, []):
                    if par not in path:
                        q.append((par, path + [par]))
            return None

        print(f"    preuves chemin {label(a)} -> ancêtre : {shortest_certs(a, x0)}")
        print(f"    preuves chemin {label(b)} -> ancêtre : {shortest_certs(b, x0)}\n")
    c.close()
    return 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main())
