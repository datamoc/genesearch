#!/usr/bin/env python3
"""Contrôle les ancêtres directs d'une personne (lecture seule).

Usage : python controle_ascendance.py arbre.db "<racine>"

Trois listes : contradictions (CERTAIN si toutes les dates en jeu sont exactes, APPROX si l'une
est « vers », « avant », « après »...), doublons probables, lignées qui s'arrêtent avant la 9e génération.
Avant elles, la part des liens parent-enfant lus sur un acte (niveau A). Les liens d'un enfant né à partir
de 1900 sont comptés « privés » : la famille garde les documents, la base ne les contient pas.
"""
import re
import sqlite3
import sys
import unicodedata
from collections import Counter, defaultdict
from pathlib import Path

from geneanet_maj import PUBLIC_BEFORE


def parse(date):
    """(année, qualificatif) ; qualificatif vide pour une date exacte."""
    m = re.search(r"\b(\d{4})\b", date or "")
    q = re.match(r"\s*(ABT|BEF|AFT|EST|CAL|BET)\b", date or "")
    return (int(m[1]) if m else None, q[1] if q else "")


def normal(name):
    return re.sub("[^a-z]", "", unicodedata.normalize("NFKD", name.lower()).encode("ascii", "ignore").decode())


def check_child(child, parents, first, sex):
    """Contradictions d'une personne avec elle-même et avec ses parents."""
    (b, bq), (d, dq) = first(child, "naissance"), first(child, "décès")
    m, mq = first(child, "mariage")
    if b and d and ((d < b and dq != "AFT" and bq != "BEF") or d - b > 105):
        yield f"âge au décès : {d - b} ans", bq + dq
    if b and m and m - b < 15 and bq != "BEF":
        yield f"marié à {m - b} ans", bq + mq
    for p in parents:
        (pb, pbq), (pd, pdq) = first(p, "naissance"), first(p, "décès")
        if b and pb and (b - pb < 15 or b - pb > (50 if sex.get(p) == "F" else 75)):
            yield f"né {b - pb} ans après le parent n°{p}", bq + pbq
        if b and pd and pdq != "AFT" and bq != "BEF" and b > pd + (sex.get(p) == "M"):
            yield f"né {b - pd} ans après la mort du parent n°{p}", bq + pdq


def main():
    if len(sys.argv) != 3:
        print(__doc__, file=sys.stderr)
        return 2
    sys.stdout.reconfigure(encoding="utf-8")
    db = sqlite3.connect(Path(sys.argv[1]).resolve().as_uri() + "?mode=ro", uri=True)
    roots = db.execute("SELECT id FROM persons WHERE full_name = ?", (sys.argv[2],)).fetchall()
    if len(roots) != 1:
        print(f"Racine : {len(roots)} personne(s) portent exactement ce nom.", file=sys.stderr)
        return 1
    names, sex = {}, {}
    for i, n, s in db.execute("SELECT id, full_name, sex FROM persons"):
        names[i], sex[i] = n, s
    events = defaultdict(list)
    for p, k, d in db.execute("SELECT person_id, kind, date FROM events ORDER BY id"):
        if parse(d)[0]:
            events[p, k].append(d)
    parents = defaultdict(list)
    for a, b in db.execute("SELECT person_a, person_b FROM relations WHERE kind = 'parent'"):
        parents[b].append(a)

    def first(person, kind):
        return min((parse(d) for d in events[person, kind]), default=(None, ""))

    def label(i):
        born, died = (" ".join(x for x in reversed([str(v or "?") for v in first(i, k)]) if x and x != "?") or "?"
                      for k in ("naissance", "décès"))
        return f"{names[i]} n°{i} ({born} – {died})"

    gen, queue = {roots[0][0]: 0}, [roots[0][0]]
    for x in queue:
        for p in parents[x]:
            if p not in gen:
                gen[p] = gen[x] + 1
                queue.append(p)
    print(f"{len(gen) - 1} ancêtres directs ; par génération : {dict(sorted(Counter(gen.values()).items()))}")

    acts = {r for r, in db.execute("""SELECT r.id FROM relations r JOIN evidence e ON e.relation_id = r.id
        WHERE r.kind = 'parent' AND e.certainty = 'A' AND coalesce(e.notes, '') NOT LIKE '[RÉFUTÉ%'""")}
    links = {(a, b): r for r, a, b in db.execute("SELECT id, person_a, person_b FROM relations WHERE kind = 'parent'")
             if b in gen}
    state = defaultdict(Counter)
    for (a, b), r in links.items():
        private = (first(b, "naissance")[0] or 0) >= PUBLIC_BEFORE
        state[gen[b] + 1]["privé" if private else "acte" if r in acts else "à prouver"] += 1
    total = sum(state.values(), Counter())
    public = total["acte"] + total["à prouver"]
    print(f"\n== Liens parent-enfant lus sur un acte : {total['acte']} sur {public}"
          f" ({100 * total['acte'] / max(public, 1):.1f} %), plus {total['privé']} privés (documents gardés par la famille)")
    for g in sorted(state)[:10]:
        print(f"gén. {g:2} : " + ", ".join(f"{state[g][k]} {k}" for k in ("privé", "acte", "à prouver") if state[g][k]))

    found = [(bool(q), gen[c], f"{label(c)} : {msg}") for c in gen for msg, q in check_child(c, parents[c], first, sex)]
    print(f"\n== Contradictions : {sum(not f[0] for f in found)} certaines, {sum(f[0] for f in found)} approximatives")
    for approx, g, text in sorted(found):
        print(f"{'APPROX ' if approx else 'CERTAIN'} gén. {g:2} {text}")

    groups = defaultdict(set)
    for (p, k), dates in events.items():
        if k in ("naissance", "décès"):
            for d in dates:
                if re.search(r"\d+ [A-Z]{3} \d{4}", d):
                    groups[normal(names[p]), k, d].add(p)
    twins = sorted({tuple(sorted(v)) for v in groups.values() if len(v) > 1})
    print(f"\n== Doublons probables (même nom, même jour) : {len(twins)}")
    for t in twins:
        print(" | ".join(label(i) for i in t))

    ends = [i for i in gen if gen[i] <= 8 and len(parents[i]) < 2]
    print(f"\n== Lignées arrêtées avant la 9e génération : {len(ends)}")
    for i in sorted(ends, key=lambda i: (gen[i], -(first(i, "naissance")[0] or 0))):
        print(f"gén. {gen[i]} {label(i)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
