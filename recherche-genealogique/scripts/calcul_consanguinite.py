#!/usr/bin/env python3
"""Coefficient de consanguinité de Wright (F) d'une personne de la base.

F(enfant) = phi(père, mère) où phi est la coancestry (coefficient de parenté
au sens de Malécot). Calculé par la méthode tabulaire récursive avec mémoïsation
sur tous les ancêtres connus ; la consanguinité des ancêtres communs est donc
prise en compte (facteur 1 + F_A).

Les parents inconnus sont traités comme des fondateurs sans lien : la valeur
obtenue est un PLANCHER.

Usage : python calcul_consanguinite.py <base.db> <id_personne>
"""
from collections import deque
import sqlite3
import sys

sys.setrecursionlimit(100000)


def main(argv=None) -> int:
    args = sys.argv[1:] if argv is None else argv
    if len(args) < 2:
        print(__doc__.strip(), file=sys.stderr)
        return 1
    db, target = args[0], int(args[1])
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

    depth = {}
    visiting = set()

    def get_depth(x):
        if x in depth:
            return depth[x]
        if x in visiting:
            raise SystemExit(f"Cycle détecté dans les relations de parenté autour de #{x}")
        visiting.add(x)
        ps = parents.get(x, [])
        depth[x] = 0 if not ps else 1 + max(get_depth(p) for p in ps)
        visiting.discard(x)
        return depth[x]

    memo = {}

    def inbreeding(x):
        ps = parents.get(x, [])
        if len(ps) < 2:
            return 0.0
        return phi(ps[0], ps[1])

    def phi(x, y):
        if x == y:
            return 0.5 * (1.0 + inbreeding(x))
        if get_depth(x) < get_depth(y):
            x, y = y, x
        key = (x, y)
        if key in memo:
            return memo[key]
        ps = parents.get(x, [])
        val = 0.5 * sum(phi(p, y) for p in ps)
        memo[key] = val
        return val

    def label(x):
        return f"#{x} {names.get(x, '?')}"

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

    def shortest_path_proof(child, anc):
        q = deque([(child, [child])])
        while q:
            p, path = q.popleft()
            if p == anc:
                return [certainty.get(rel_id.get((v, u)), "-") for u, v in zip(path, path[1:])]
            for par in parents.get(p, []):
                if par not in path:
                    q.append((par, path + [par]))
        return None

    ps = parents.get(target, [])
    print(f"Cible : {label(target)}")
    if len(ps) < 2:
        print("Parents inconnus ou incomplets : F non calculable (plancher 0).")
        c.close()
        return 0
    fa, mo = ps[0], ps[1]
    print(f"Père : {label(fa)} (F = {inbreeding(fa):.6f})")
    print(f"Mère : {label(mo)} (F = {inbreeding(mo):.6f})")

    up_f, up_m = ancestors_with_paths(fa), ancestors_with_paths(mo)
    common = set(up_f) & set(up_m)
    above = set()
    for x in common:
        above |= (set(ancestors_with_paths(x)) - {x}) & common
    lca = sorted(common - above, key=lambda x: min(up_f[x]) + min(up_m[x]))

    print(f"\nAncêtres communs des parents : {len(common)} dont {len(lca)} plus récents")
    total_recent = 0.0
    for x in lca:
        contrib = 0.0
        for n1, c1 in up_f[x].items():
            for n2, c2 in up_m[x].items():
                contrib += c1 * c2 * 0.5 ** (n1 + n2 + 1)
        val = contrib * (1 + inbreeding(x))
        total_recent += val
        gens = f"père {sorted(up_f[x])} / mère {sorted(up_m[x])}"
        print(f"  {label(x):50s} gens {gens:24s} F_propre={inbreeding(x):.5f} contrib={val:.6f}")

    F = inbreeding(target)
    print(f"\n=== F({label(target)}) = {F:.6f} = {100 * F:.4f} % ===")
    print(f"(somme sur les ancêtres communs récents : {total_recent:.6f})")
    print("Valeur PLANCHER : l'arbre ne contient que les liens connus.")
    c.close()
    return 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(main())
