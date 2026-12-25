#!/usr/bin/env python3
"""Building blocks shared by the GEDCOM export: text lines, identifiers, families, marriages.

Standard library only; no database access and no command line.
"""
import re

TAGS = {
    "naissance": "BIRT", "baptême": "CHR", "décès": "DEAT", "inhumation": "BURI",
    "profession": "OCCU", "résidence": "RESI", "émigration": "EMIG", "immigration": "IMMI",
    "recensement": "CENS",
}

QUAY = {"A": "3", "B": "2", "C": "1"}  # primary / secondary / questionable

LARGEUR = 200  # caractères max de texte par ligne GEDCOM (la norme limite la ligne à 255)

UNIONS = ("époux", "union")


def clean(text) -> str:
    return " ".join(str(text).split()) if text else ""


def _tranches(texte: str) -> list:
    """Coupe un texte long. Jamais à côté d'une espace : des logiciels suppriment celles des bords."""
    morceaux = []
    while len(texte) > LARGEUR:
        fin = LARGEUR
        while fin > 1 and (texte[fin - 1].isspace() or texte[fin].isspace()):
            fin -= 1
        if fin == 1:
            fin = LARGEUR
        morceaux.append(texte[:fin])
        texte = texte[fin:]
    return morceaux + [texte]


def ligne_note(niveau: int, tag: str, texte) -> list:
    """Émet une valeur texte : CONT pour un vrai retour à la ligne, CONC pour une coupure technique."""
    texte = re.sub(r"\r\n?|[\x0b\x0c\x85\u2028\u2029]", "\n", str(texte or "")).strip()
    if not texte:
        return []
    lignes = []
    for i, paragraphe in enumerate(texte.split("\n")):
        for j, morceau in enumerate(_tranches(paragraphe)):
            if i == 0 and j == 0:
                lignes.append(f"{niveau} {tag} {morceau}")
            else:
                lignes.append(f"{niveau + 1} {'CONC' if j else 'CONT'} {morceau}")
    return lignes


def identifiants(persons) -> dict:
    """Un identifiant GEDCOM unique par personne : celui d'origine s'il est libre, sinon un nouveau.

    Sans ce contrôle, la fiche n° 1 sans identifiant et une fiche d'origine @I1@ se confondraient.
    F, S, L, H et E suivis d'un nombre sont réservés aux autres enregistrements de l'export.
    """
    refs, pris = {}, set()
    for pid, p in persons.items():
        origine = (p["gedcom_id"] or "").strip().strip("@")
        if origine and origine not in pris and not re.fullmatch(r"[FSLHE]\d+", origine):
            refs[pid] = origine
            pris.add(origine)
    for pid in persons:
        if pid not in refs:
            nouveau, n = f"I{pid}", 1
            while nouveau in pris:
                n += 1
                nouveau = f"I{pid}X{n}"
            refs[pid] = nouveau
            pris.add(nouveau)
    return {pid: f"@{ref}@" for pid, ref in refs.items()}


def build_families(conn):
    """Regroupe en familles : un couple (époux) + enfants communs, ou parent(s) seul(s) + enfants."""
    parents_of = {}
    for r in conn.execute("SELECT person_a, person_b FROM relations WHERE kind='parent'"):
        parents_of.setdefault(r["person_b"], set()).add(r["person_a"])
    fams, used = [], set()
    seen = set()
    for r in conn.execute("SELECT person_a, person_b FROM relations WHERE kind IN ('époux', 'union') ORDER BY id"):
        pair = frozenset((r["person_a"], r["person_b"]))
        if pair in seen:
            continue
        seen.add(pair)
        children = sorted(c for c, ps in parents_of.items() if pair <= ps)
        used.update(children)
        fams.append((sorted(pair), children))
    singles = {}
    for c, ps in parents_of.items():
        if c not in used:
            singles.setdefault(frozenset(ps), []).append(c)
    fams += [(sorted(ps), sorted(children)) for ps, children in singles.items()]
    return fams


def mariages_par_famille(fams, evenements) -> tuple:
    """Attribue les événements « mariage » (enregistrés par personne) aux bons couples.

    Un événement va au couple si les deux époux portent la même date et le même lieu, ou si la
    personne n'a qu'un seul conjoint. Sinon la base ne dit pas de quelle union il s'agit : il est
    rendu à part, pour être écrit sur la fiche de la personne et non attribué au hasard.

    Renvoie ({numéro de famille: [groupe d'événements identiques, ...]}, {événements restants}).
    """
    couples = {i: m for i, (m, _) in enumerate(fams, 1) if len(m) == 2}
    conjoints = {}
    for membres in couples.values():
        for m in membres:
            conjoints[m] = conjoints.get(m, 0) + 1
    mariages = {}
    for pid, liste in evenements.items():
        mariages[pid] = [e for e in liste if e["kind"] == "mariage"]

    def cle(e):
        return clean(e["date"]), clean(e["place"])

    par_famille, places = {}, set()
    for i, (a, b) in couples.items():
        communs = {cle(e) for e in mariages.get(a, [])} & {cle(e) for e in mariages.get(b, [])}
        communs.discard(("", ""))
        groupes = {}
        for m in (a, b):
            for e in mariages.get(m, []):
                if e["id"] not in places and (cle(e) in communs or conjoints[m] == 1):
                    # Deux fois le même mariage chez la même personne : deux événements distincts.
                    rang = sum(e2["person_id"] == m for g in groupes.values() for e2 in g if cle(e2) == cle(e))
                    groupes.setdefault((cle(e), rang), []).append(e)
                    places.add(e["id"])
        if groupes:
            par_famille[i] = list(groupes.values())
    restants = {e["id"] for liste in mariages.values() for e in liste if e["id"] not in places}
    return par_famille, restants
