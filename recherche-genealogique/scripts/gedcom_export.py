#!/usr/bin/env python3
"""Export the investigation database as GEDCOM 5.5.1 (UTF-8), importable into Geneanet, Heredis, Ancestris.

Usage: python gedcom_export.py investigation.db tree_out.ged [--complet] [--vivants] [--journal]

Default export: persons, events and relations (époux, parent); certainty levels A/B/C stay in
the database. With --complet the export also carries sources (SOUR records), proofs as source
citations (QUAY mapped from A/B/C, claim, reader and transcription in NOTE/CONT), every event
kind (unknown kinds as EVEN/TYPE), event details, birth names, original GEDCOM ids, images
(OBJE FILE) and relation proofs. A proof without source keeps its certainty level in the NOTE
text. Probably living people are MASKED by default (name, dates,
places, sensitive links and texts mentioning them); --vivants disables masking for a local
backup only. --journal adds research log and help requests as custom _LOG/_HELP records.
"""
import sqlite3
import sys
from datetime import date
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import i18n  # noqa: E402
from i18n import tr  # noqa: E402

TAGS = {
    "naissance": "BIRT", "baptême": "CHR", "décès": "DEAT", "inhumation": "BURI",
    "profession": "OCCU", "résidence": "RESI", "émigration": "EMIG", "immigration": "IMMI",
    "recensement": "CENS",
}

QUAY = {"A": "3", "B": "2", "C": "1"}  # primary / secondary / questionable

LARGEUR = 200  # caractères max par ligne GEDCOM (CONT pour la suite)


def clean(text) -> str:
    return " ".join(str(text).split()) if text else ""


def ligne_note(niveau: int, tag: str, texte: str) -> list:
    """Émet une ligne NOTE/TITL... découpée en CONT si trop étendue (coupure aux espaces,
    puis forcée pour les mots dépassant la limite, ex. URL)."""
    texte = clean(texte)
    if not texte:
        return []
    morceaux, courant = [], ""
    for mot in texte.split(" "):
        while len(mot) > LARGEUR:  # mot insécable au-delà de la limite : coupure forcée
            if courant:
                morceaux.append(courant)
                courant = ""
            morceaux.append(mot[:LARGEUR])
            mot = mot[LARGEUR:]
        if len(courant) + len(mot) + 1 > LARGEUR:
            morceaux.append(courant)
            courant = mot
        else:
            courant = f"{courant} {mot}".strip()
    if courant:
        morceaux.append(courant)
    lignes = [f"{niveau} {tag} {morceaux[0]}"]
    lignes += [f"{niveau + 1} CONT {m}" for m in morceaux[1:]]
    return lignes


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


def export_simple(conn, out_path: Path) -> tuple:
    """Export par défaut (inchangé) : personnes, événements standards, familles, notes."""
    persons = conn.execute("SELECT * FROM persons ORDER BY id").fetchall()
    sex = {p["id"]: p["sex"] for p in persons}
    fams = build_families(conn)
    fams_of, famc_of = {}, {}
    for i, (members, children) in enumerate(fams, 1):
        for m in members:
            fams_of.setdefault(m, []).append(i)
        for c in children:
            famc_of.setdefault(c, []).append(i)

    lines = ["0 HEAD", "1 SOUR recherche-genealogique", "1 GEDC", "2 VERS 5.5.1", "2 FORM LINEAGE-LINKED",
             "1 CHAR UTF-8"]

    for p in persons:
        given, surname = clean(p["given_names"]), clean(p["surname"])
        if not (given or surname):
            given = clean(p["full_name"])
        lines.append(f"0 @I{p['id']}@ INDI")
        lines += ligne_note(1, "NAME", f"{given} /{surname}/")
        if p["sex"]:
            lines.append(f"1 SEX {p['sex']}")
        for e in conn.execute("SELECT * FROM events WHERE person_id=? ORDER BY id", (p["id"],)):
            tag = TAGS.get(e["kind"])
            if not tag:
                continue  # le mariage est exporté dans la famille (FAM)
            if tag == "OCCU" and e["details"]:
                lines += ligne_note(1, tag, e["details"])
            else:
                lines.append(f"1 {tag}")
            if e["date"]:
                lines += ligne_note(2, "DATE", e["date"])
            if e["place"]:
                lines += ligne_note(2, "PLAC", e["place"])
        for f in fams_of.get(p["id"], []):
            lines.append(f"1 FAMS @F{f}@")
        for f in famc_of.get(p["id"], []):
            lines.append(f"1 FAMC @F{f}@")
        if p["notes"]:
            lines.append(f"1 NOTE {clean(p['notes'])}")

    for i, (members, children) in enumerate(fams, 1):
        lines.append(f"0 @F{i}@ FAM")
        for m in members:
            lines.append(f"1 {'WIFE' if sex.get(m) == 'F' else 'HUSB'} @I{m}@")
        for c in children:
            lines.append(f"1 CHIL @I{c}@")
        if len(members) == 2:
            marr = conn.execute(
                "SELECT date, place FROM events WHERE kind='mariage' AND person_id IN (?,?) ORDER BY id LIMIT 1",
                members).fetchone()
            if marr:
                lines.append("1 MARR")
                if marr["date"]:
                    lines += ligne_note(2, "DATE", marr["date"])
                if marr["place"]:
                    lines += ligne_note(2, "PLAC", marr["place"])

    lines.append("0 TRLR")
    out_path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return len(persons), len(fams)


def export_complet(conn, db_path: Path, out_path: Path, mask: bool, journal: bool) -> dict:
    """Export complet : sources, preuves (QUAY + transcriptions), tous les événements,
    images, identifiants d'origine ; vivants masqués sauf si mask=False."""
    from analyse_arbre import Tree
    from rapport_preuves import living_people, name_pattern, fold

    tree = Tree(str(db_path))
    try:
        vivant = living_people(tree, date.today().year) if mask else set()
        pattern = name_pattern(tree, vivant) if mask and vivant else None
    finally:
        tree.db.close()  # Tree loads everything in __init__; release the file lock

    def sensible(*textes) -> bool:
        return bool(pattern) and any(pattern.search(fold(t)) for t in textes if t)

    def texte_brut(text) -> str:
        """Texte nettoyé, ou marqueur de masquage s'il nomme une personne vivante."""
        if not text:
            return ""
        return tr("exp.masked.note") if sensible(text) else clean(text)

    # Preuves indexées par événement et par relation
    prev_event, prev_rel = {}, {}
    for row in conn.execute(
            "SELECT id, claim, event_id, relation_id, source_id, certainty, reader, notes "
            "FROM evidence ORDER BY id"):
        row = dict(row)
        if row["event_id"] is not None:
            prev_event.setdefault(row["event_id"], []).append(row)
        if row["relation_id"] is not None:
            prev_rel.setdefault(row["relation_id"], []).append(row)

    sources = {r["id"]: dict(r) for r in conn.execute("SELECT * FROM sources")}
    persons = {r["id"]: dict(r) for r in conn.execute("SELECT * FROM persons ORDER BY id")}
    sex = {pid: p["sex"] for pid, p in persons.items()}

    racine = None  # personne racine (sosa 1), tag custom _ROOT dans l'export
    try:
        row = conn.execute("SELECT valeur FROM parametres WHERE cle='racine_person_id'").fetchone()
        racine = int(row["valeur"]) if row and row["valeur"] else None
    except (sqlite3.OperationalError, ValueError):
        pass  # table parametres absente (bases anciennes) ou valeur invalide

    def ref_indi(pid) -> str:
        gid = (persons[pid]["gedcom_id"] or "").strip().strip("@")
        return f"@{gid}@" if gid else f"@I{pid}@"

    def ref_source(sid) -> str:
        return f"@S{sid}@"

    def citation(preuve, niveau: int) -> list:
        """Citation d'une preuve : SOUR + PAGE + QUAY + NOTE (claim, lecteur, transcription)."""
        corps = " ".join(x for x in (preuve["claim"],
                                    f"({preuve['reader']})" if preuve["reader"] else "",
                                    preuve["notes"] or "") if x)
        lignes = []
        sid = preuve["source_id"]
        if sid and sid in sources:
            lignes.append(f"{niveau} SOUR {ref_source(sid)}")
            src = sources[sid]
            if src["reference"] and not sensible(src["reference"]):
                lignes += ligne_note(niveau + 1, "PAGE", src["reference"])
            quay = QUAY.get((preuve["certainty"] or "").upper())
            if quay:
                lignes.append(f"{niveau + 1} QUAY {quay}")
            lignes += ligne_note(niveau + 1, "NOTE", texte_brut(corps))
        else:
            # No source: no SOUR citation is possible, so keep the certainty
            # level in the NOTE text instead of losing it.
            if preuve["certainty"]:
                corps = f"{tr('exp.certainty', level=preuve['certainty'])} — {corps}"
            lignes += ligne_note(niveau + 1, "NOTE", texte_brut(corps))
        return lignes

    # Familles + table relation -> famille
    fams = build_families(conn)
    pair_fam, parent_fam = {}, {}
    for i, (members, children) in enumerate(fams, 1):
        if len(members) == 2:
            pair_fam[frozenset(members)] = i
        for c in children:
            for m in members:
                parent_fam[(m, c)] = i
    rel_par_fam = {}
    for r in conn.execute("SELECT id, person_a, person_b, kind FROM relations"):
        if r["kind"] in ("époux", "union"):
            f = pair_fam.get(frozenset((r["person_a"], r["person_b"])))
        elif r["kind"] == "parent":
            f = parent_fam.get((r["person_a"], r["person_b"]))
        else:
            f = None
        if f:
            rel_par_fam.setdefault(f, []).append(r["id"])

    # Première passe : familles valides (membres/enfants non masqués) et liens INDI
    fams_valides, fams_of, famc_of = {}, {}, {}
    for i, (members, children) in enumerate(fams, 1):
        membres = [m for m in members if m not in vivant]
        enfants = [c for c in children if c not in vivant]
        if not membres and not enfants:
            continue
        fams_valides[i] = (membres, enfants)
        for m in membres:
            fams_of.setdefault(m, []).append(i)
        for c in enfants:
            famc_of.setdefault(c, []).append(i)

    lines = ["0 HEAD", "1 SOUR recherche-genealogique", "1 GEDC", "2 VERS 5.5.1",
             "2 FORM LINEAGE-LINKED", "1 CHAR UTF-8"]
    n_citations = 0

    # --- Personnes (avec liens FAMS/FAMC vers les familles valides) ---
    for pid, p in persons.items():
        lines.append(f"0 {ref_indi(pid)} INDI")
        if pid == racine:
            lines.append("1 _ROOT Y")  # personne racine (sosa 1), tag custom
        if pid in vivant:
            lines.append(f"1 NAME {tr('exp.masked.name')}")
            continue
        given, surname = clean(p["given_names"]), clean(p["surname"])
        if not (given or surname):
            given = clean(p["full_name"])
        lines += ligne_note(1, "NAME", f"{given} /{surname}/")
        if p["birth_name"] and clean(p["birth_name"]) != clean(p["full_name"]):
            lines += ligne_note(2, "NICK", p["birth_name"])
        if p["sex"]:
            lines.append(f"1 SEX {p['sex']}")
        for e in conn.execute("SELECT * FROM events WHERE person_id=? ORDER BY id", (pid,)):
            e = dict(e)
            if e["kind"] == "mariage":
                continue  # exporté dans la famille (FAM)
            tag = TAGS.get(e["kind"])
            if tag:
                lines.append(f"1 {tag}")
            else:
                lines.append("1 EVEN")
                lines += ligne_note(2, "TYPE", e["kind"])
            if e["date"]:
                lines += ligne_note(2, "DATE", e["date"])
            if e["place"]:
                lines += ligne_note(2, "PLAC", e["place"])
            if e["details"]:
                lines += ligne_note(2, "NOTE", texte_brut(e["details"]))
            for preuve in prev_event.get(e["id"], []):
                lines += citation(preuve, 2)
                n_citations += 1
        for f in fams_of.get(pid, []):
            lines.append(f"1 FAMS @F{f}@")
        for f in famc_of.get(pid, []):
            lines.append(f"1 FAMC @F{f}@")
        if p["notes"]:
            lines += ligne_note(1, "NOTE", texte_brut(p["notes"]))

    # --- Familles ---
    for i, (membres, enfants) in fams_valides.items():
        lines.append(f"0 @F{i}@ FAM")
        for m in membres:
            lines.append(f"1 {'WIFE' if sex.get(m) == 'F' else 'HUSB'} {ref_indi(m)}")
        for c in enfants:
            lines.append(f"1 CHIL {ref_indi(c)}")
        if len(membres) == 2:
            marr = conn.execute(
                "SELECT id, date, place FROM events WHERE kind='mariage' AND person_id IN (?,?) "
                "ORDER BY id LIMIT 1", membres).fetchone()
            if marr and not sensible(marr["date"], marr["place"]):
                lines.append("1 MARR")
                if marr["date"]:
                    lines += ligne_note(2, "DATE", marr["date"])
                if marr["place"]:
                    lines += ligne_note(2, "PLAC", marr["place"])
                for preuve in prev_event.get(marr["id"], []):
                    lines += citation(preuve, 2)
                    n_citations += 1
        for rid in rel_par_fam.get(i, []):
            for preuve in prev_rel.get(rid, []):
                lines += citation(preuve, 1)
                n_citations += 1

    # --- Sources ---
    n_sources = 0
    for sid, src in sources.items():
        lines.append(f"0 {ref_source(sid)} SOUR")
        if sensible(src["label"], src["reference"], src["url"]):
            lines.append(f"1 TITL {tr('exp.masked.note')}")
            n_sources += 1
            continue
        lines += ligne_note(1, "TITL", src["label"] or src["reference"] or f"Source {sid}")
        if src["reference"]:
            lines += ligne_note(1, "ABBR", src["reference"])
        if src["url"]:
            lines += ligne_note(1, "NOTE", src["url"])
        if src["consulted"]:
            lines += ligne_note(1, "NOTE", src["consulted"])
        for f in (f.strip() for f in (src["local_file"] or "").split(";") if f.strip()):
            lines.append("1 OBJE")
            lines += ligne_note(2, "FILE", f)
        n_sources += 1

    # --- Journal de recherche et demandes d'aide (option) ---
    n_journal = 0
    if journal:
        for r in conn.execute("SELECT * FROM research_log ORDER BY id"):
            corps = " | ".join(x for x in (r["base"], r["query"], r["period"] or "",
                                           r["result"], r["next_step"] or "") if x)
            lines.append(f"0 @L{r['id']}@ _LOG")
            if r["searched_on"]:
                lines.append(f"1 DATE {clean(r['searched_on'])}")
            lines += ligne_note(1, "NOTE", texte_brut(corps))
            n_journal += 1
        for r in conn.execute("SELECT * FROM help_requests ORDER BY id"):
            corps = " | ".join(x for x in (r["request"], r["answer"] or "", r["status"] or "") if x)
            lines.append(f"0 @H{r['id']}@ _HELP")
            if r["asked_on"]:
                lines.append(f"1 DATE {clean(r['asked_on'])}")
            lines += ligne_note(1, "NOTE", texte_brut(corps))
            n_journal += 1

    lines.append("0 TRLR")
    out_path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return {"persons": len(persons), "masked": len(vivant), "fams": len(fams_valides),
            "sources": n_sources, "citations": n_citations, "journal": n_journal}


def main() -> int:
    args = i18n.init(sys.argv[1:])
    options = {a for a in args if a.startswith("--")}
    posisi = [a for a in args if not a.startswith("--")]
    if len(posisi) != 2 or options - {"--complet", "--vivants", "--journal"}:
        print(tr("exp.help"), file=sys.stderr)
        return 2
    db_path, out_path = Path(posisi[0]), Path(posisi[1])
    conn = sqlite3.connect(db_path)
    conn.row_factory = sqlite3.Row
    try:
        if "--complet" not in options:
            persons, fams = export_simple(conn, out_path)
            print(tr("exp.done", persons=persons, fams=fams, out=out_path))
            return 0
        if "--vivants" in options:
            print(tr("exp.warning.vivants"), file=sys.stderr)
        stats = export_complet(conn, db_path, out_path,
                               mask="--vivants" not in options,
                               journal="--journal" in options)
        print(tr("exp.complet.done", persons=stats["persons"], masked=stats["masked"],
                 fams=stats["fams"], sources=stats["sources"],
                 citations=stats["citations"], journal=stats["journal"], out=out_path))
        return 0
    finally:
        conn.close()


if __name__ == "__main__":
    sys.exit(main())
