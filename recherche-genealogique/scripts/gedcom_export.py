#!/usr/bin/env python3
"""Export the investigation database as GEDCOM 5.5.1 (UTF-8), importable into Geneanet, Heredis, Ancestris.

Usage: python gedcom_export.py investigation.db tree_out.ged [--complet] [--vivants] [--journal]

Probably living people are MASKED by default in every mode (name, dates, places, links and
texts naming them); --vivants disables masking, for a local file only.

Default export: persons, events and relations; certainty levels A/B/C stay in the database.
With --complet the export also carries sources (SOUR records), proofs as source citations
(QUAY mapped from A/B/C), every event kind (unknown kinds as EVEN/TYPE), event details, birth
names, original GEDCOM ids and images (OBJE FILE). Tags starting with an underscore repeat what
GEDCOM cannot say (_CERT, _CLAIM, _READER, _NOTES, _REL, _FOR…): other programs ignore them and
`gedcom_import.py --restaurer` reads them back. --journal adds research log and help requests.
"""
import os
import sqlite3
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import i18n  # noqa: E402
from gedcom_masque import FuiteDetectee, Masque  # noqa: E402
from gedcom_texte import (  # noqa: E402
    QUAY, TAGS, UNIONS, build_families, clean, identifiants, ligne_note, mariages_par_famille,
)
from i18n import tr  # noqa: E402

ENTETE = ["0 HEAD", "1 SOUR recherche-genealogique", "1 GEDC", "2 VERS 5.5.1",
          "2 FORM LINEAGE-LINKED", "1 CHAR UTF-8"]


def chemin_base(conn) -> str:
    return next(r[2] for r in conn.execute("PRAGMA database_list") if r[1] == "main")


def ecrire(lines: list, out_path: Path, masque: Masque) -> None:
    """Écrit à côté, contrôle, puis met en place : un export refusé ne laisse aucun fichier."""
    out_path = Path(out_path)
    provisoire = out_path.with_name(out_path.name + ".provisoire")
    try:
        provisoire.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
        masque.controler(provisoire)
        os.replace(provisoire, out_path)
    finally:
        provisoire.unlink(missing_ok=True)


class Lecture:
    """Tables utiles, chargées une fois, et familles dont les membres masqués sont retirés."""

    def __init__(self, conn, masque: Masque):
        self.persons = {r["id"]: dict(r) for r in conn.execute("SELECT * FROM persons ORDER BY id")}
        self.evenements = {}
        for r in conn.execute("SELECT * FROM events ORDER BY id"):
            self.evenements.setdefault(r["person_id"], []).append(dict(r))
        self.fams = build_families(conn)
        self.mariages, self.mariages_restants = mariages_par_famille(self.fams, self.evenements)
        self.valides, self.fams_of, self.famc_of = {}, {}, {}
        for i, (members, children) in enumerate(self.fams, 1):
            membres = [m for m in members if m not in masque.vivants]
            enfants = [c for c in children if c not in masque.vivants]
            if not membres and not enfants:
                continue
            self.valides[i] = (membres, enfants)
            for m in membres:
                self.fams_of.setdefault(m, []).append(i)
            for c in enfants:
                self.famc_of.setdefault(c, []).append(i)

    def role(self, pid) -> str:
        return "WIFE" if self.persons[pid]["sex"] == "F" else "HUSB"


def lignes_nom(p) -> list:
    # La barre oblique délimite le nom de famille en GEDCOM : elle ne peut pas en faire partie.
    given, surname = (clean(p[c]).replace("/", "-") for c in ("given_names", "surname"))
    if not (given or surname):
        given = clean(p["full_name"]).replace("/", "-")
    return ligne_note(1, "NAME", f"{given} /{surname}/")


def lignes_date_lieu(e, masque: Masque) -> list:
    return (ligne_note(2, "DATE", masque.texte(clean(e["date"])))
            + ligne_note(2, "PLAC", masque.texte(clean(e["place"]))))


def export_simple(conn, out_path: Path, mask: bool = True) -> tuple:
    """Export par défaut : personnes, événements standards, familles, notes. Vivants masqués."""
    masque = Masque(chemin_base(conn), mask)
    base = Lecture(conn, masque)
    lines = list(ENTETE)
    for pid, p in base.persons.items():
        lines.append(f"0 @I{pid}@ INDI")
        if pid in masque.vivants:
            lines.append(f"1 NAME {tr('exp.masked.name')}")
            continue
        lines += lignes_nom(p)
        if p["sex"]:
            lines.append(f"1 SEX {p['sex']}")
        for e in base.evenements.get(pid, []):
            tag = TAGS.get(e["kind"])
            if e["id"] in base.mariages_restants:
                lines += ["1 EVEN", f"2 TYPE {e['kind']}"]
            elif not tag:
                continue  # le mariage est exporté dans la famille (FAM)
            else:
                metier = ligne_note(1, tag, masque.texte(e["details"])) if tag == "OCCU" else []
                lines += metier or [f"1 {tag}"]
            lines += lignes_date_lieu(e, masque)
        lines += [f"1 FAMS @F{f}@" for f in base.fams_of.get(pid, [])]
        lines += [f"1 FAMC @F{f}@" for f in base.famc_of.get(pid, [])]
        lines += ligne_note(1, "NOTE", masque.texte(p["notes"]))
    for i, (membres, enfants) in base.valides.items():
        lines.append(f"0 @F{i}@ FAM")
        lines += [f"1 {base.role(m)} @I{m}@" for m in membres]
        lines += [f"1 CHIL @I{c}@" for c in enfants]
        if len(membres) == 2:
            for groupe in base.mariages.get(i, []):
                lines.append("1 MARR")
                lines += lignes_date_lieu(groupe[0], masque)
    lines.append("0 TRLR")
    ecrire(lines, out_path, masque)
    return len(base.persons), len(base.valides)


class ExportComplet:
    def __init__(self, conn, masque: Masque):
        self.conn, self.masque = conn, masque
        self.base = Lecture(conn, masque)
        self.sources = {r["id"]: dict(r) for r in conn.execute("SELECT * FROM sources")}
        self.refs = identifiants(self.base.persons)
        self.n_citations = 0
        self.preuves_event, self.preuves_rel, self.preuves_libres = {}, {}, []
        for row in map(dict, conn.execute("SELECT * FROM evidence ORDER BY id")):
            if row["event_id"] is not None:
                self.preuves_event.setdefault(row["event_id"], []).append(row)
            elif row["relation_id"] is not None:
                self.preuves_rel.setdefault(row["relation_id"], []).append(row)
            else:
                self.preuves_libres.append(row)

    def racine(self):
        """Personne racine (sosa 1), ou None : table absente (base ancienne) ou valeur invalide."""
        try:
            row = self.conn.execute(
                "SELECT valeur FROM parametres WHERE cle='racine_person_id'").fetchone()
            return int(row["valeur"]) if row and row["valeur"] else None
        except (sqlite3.OperationalError, ValueError):
            return None

    def citation(self, preuve, niveau: int, extra=()) -> list:
        """Une preuve : lisible par tout logiciel (SOUR, PAGE, QUAY, NOTE), et relisible à l'identique."""
        self.n_citations += 1
        masque, n = self.masque, niveau + 1
        certitude = (preuve["certainty"] or "").strip().upper()
        notes = preuve["notes"] or ""
        refutee = notes.lstrip().upper().startswith(("[RÉFUTÉ", "[REFUTE"))
        corps = " ".join(x for x in (preuve["claim"], f"({preuve['reader']})" if preuve["reader"] else "",
                                     notes) if x)
        source = self.sources.get(preuve["source_id"])
        if source:
            lignes = [f"{niveau} SOUR @S{source['id']}@"]
            lignes += ligne_note(n, "PAGE", masque.texte(clean(source["reference"])))
            if certitude in QUAY:
                # Une preuve réfutée ne doit pas passer pour bonne dans un autre logiciel.
                lignes.append(f"{n} QUAY {'0' if refutee else QUAY[certitude]}")
        else:
            # Pas de source : pas de citation possible, donc une NOTE qui garde le niveau.
            lignes, n = [f"{niveau} SOUR {tr('exp.nosource')}"], niveau + 1
            if certitude:
                corps = f"{tr('exp.certainty', level=certitude)} — {corps}"
        lignes += ligne_note(n, "NOTE", masque.texte(corps))
        if certitude:
            lignes.append(f"{n} _CERT {certitude}")
        for tag, valeur in (("_CLAIM", preuve["claim"]), ("_READER", preuve["reader"]), ("_NOTES", notes)):
            lignes += ligne_note(n, tag, masque.texte(valeur))
        return lignes + [f"{n} {x}" for x in extra]

    def evenement(self, e) -> list:
        tag, details = TAGS.get(e["kind"]), self.masque.texte(e["details"])
        if tag == "OCCU" and details:
            lignes = ligne_note(1, tag, details)  # le métier est la valeur même de OCCU
        else:
            lignes = [f"1 {tag}"] if tag else ["1 EVEN"] + ligne_note(2, "TYPE", self.masque.texte(e["kind"]))
        lignes += lignes_date_lieu(e, self.masque)
        if tag != "OCCU":
            lignes += ligne_note(2, "NOTE", details)
        for preuve in self.preuves_event.get(e["id"], []):
            lignes += self.citation(preuve, 2)
        return lignes

    def personne(self, pid, p, racine) -> list:
        lignes = [f"0 {self.refs[pid]} INDI"]
        if pid == racine:
            lignes.append("1 _ROOT Y")
        if pid in self.masque.vivants:
            return lignes + [f"1 NAME {tr('exp.masked.name')}"]
        lignes += lignes_nom(p)
        if p["birth_name"] and clean(p["birth_name"]) != clean(p["full_name"]):
            lignes += ligne_note(2, "NICK", self.masque.texte(p["birth_name"]))
        compose = " ".join(x for x in (clean(p["given_names"]), clean(p["surname"]).upper())
                           if x).replace("/", "-")
        if p["full_name"] != compose:
            lignes += ligne_note(2, "_FULL", self.masque.texte(p["full_name"]))
        if p["sex"]:
            lignes.append(f"1 SEX {p['sex']}")
        for e in self.base.evenements.get(pid, []):
            if e["kind"] != "mariage" or e["id"] in self.base.mariages_restants:
                lignes += self.evenement(e)
        lignes += [f"1 FAMS @F{f}@" for f in self.base.fams_of.get(pid, [])]
        lignes += [f"1 FAMC @F{f}@" for f in self.base.famc_of.get(pid, [])]
        return lignes + ligne_note(1, "NOTE", self.masque.texte(p["notes"]))

    def mariage(self, groupe) -> list:
        """Un mariage du couple ; _FOR dit chez quel époux chaque événement est enregistré."""
        lignes = ["1 MARR"] + lignes_date_lieu(groupe[0], self.masque)
        for e in groupe:
            ref = self.refs[e["person_id"]]
            lignes.append(f"2 _FOR {ref}")
            details = ligne_note(3, "NOTE", self.masque.texte(e["details"]))
            lignes += details
            for preuve in self.preuves_event.get(e["id"], []):
                lignes += self.citation(preuve, 2, [f"_FOR {ref}"])
        textes = dict.fromkeys(self.masque.texte(e["details"]) for e in groupe if e["details"])
        for texte in textes:
            lignes += ligne_note(2, "NOTE", texte)
        return lignes

    def familles(self) -> list:
        base, vivants, lignes = self.base, self.masque.vivants, []
        relations, unis = {}, set()
        paires = {frozenset(m): i for i, (m, _) in enumerate(base.fams, 1) if len(m) == 2}
        filiations = {(m, c): i for i, (ms, cs) in enumerate(base.fams, 1) for c in cs for m in ms}
        for r in self.conn.execute("SELECT id, person_a, person_b, kind FROM relations ORDER BY id"):
            a, b = r["person_a"], r["person_b"]
            if a in vivants or b in vivants:
                continue  # la preuve décrirait le lien d'une personne masquée
            i = paires.get(frozenset((a, b))) if r["kind"] in UNIONS else filiations.get((a, b))
            if i and r["kind"] in UNIONS:
                unis.add(i)
            if i:
                relations.setdefault(i, []).append(r)
        for i, (membres, enfants) in base.valides.items():
            lignes.append(f"0 @F{i}@ FAM")
            lignes += [f"1 {base.role(m)} {self.refs[m]}" for m in membres]
            lignes += [f"1 CHIL {self.refs[c]}" for c in enfants]
            if len(membres) == 2:
                if i not in unis:
                    lignes.append("1 _COPARENTS Y")  # parents du même enfant, sans union dans la base
                for groupe in base.mariages.get(i, []):
                    lignes += self.mariage(groupe)
            for r in relations.get(i, []):
                lien = f"_REL {r['kind']} {self.refs[r['person_a']]} {self.refs[r['person_b']]}"
                for preuve in self.preuves_rel.get(r["id"], []):
                    lignes += self.citation(preuve, 1, [lien])
        return lignes

    def notices_sources(self) -> list:
        lignes, masque = [], self.masque
        for sid, src in self.sources.items():
            lignes.append(f"0 @S{sid}@ SOUR")
            if masque.nomme_un_vivant(src["label"], src["reference"], src["url"], src["local_file"]):
                lignes.append(f"1 TITL {tr('exp.masked.note')}")
                continue
            lignes += ligne_note(1, "TITL", src["label"] or src["reference"] or f"Source {sid}")
            lignes += ligne_note(1, "ABBR", src["reference"])
            lignes += ligne_note(1, "NOTE", src["url"])
            lignes += ligne_note(1, "_URL", src["url"])
            lignes += ligne_note(1, "_CONSULTED", src["consulted"])
            for f in (f.strip() for f in (src["local_file"] or "").split(";") if f.strip()):
                lignes += ["1 OBJE"] + ligne_note(2, "FILE", f)
        return lignes

    def journal(self) -> list:
        lignes = []
        for table, prefixe, tag, jour, champs in (
                ("research_log", "L", "_LOG", "searched_on", ("base", "query", "period", "result", "next_step")),
                ("help_requests", "H", "_HELP", "asked_on", ("request", "answer", "status"))):
            for r in self.conn.execute(f"SELECT * FROM {table} ORDER BY id"):
                lignes.append(f"0 @{prefixe}{r['id']}@ {tag}")
                lignes += ligne_note(1, "DATE", clean(r[jour]))
                lignes += ligne_note(1, "NOTE", self.masque.texte(" | ".join(r[c] for c in champs if r[c])))
        return lignes


def export_complet(conn, db_path: Path, out_path: Path, mask: bool, journal: bool) -> dict:
    """Export complet : sources, preuves, tous les événements ; vivants masqués sauf si mask=False."""
    masque = Masque(db_path, mask)
    export = ExportComplet(conn, masque)
    racine, lines = export.racine(), list(ENTETE)
    for pid, p in export.base.persons.items():
        lines += export.personne(pid, p, racine)
    lines += export.familles()
    if not mask:
        # Preuves rattachées ni à un événement ni à une relation : gardées dans le fichier privé.
        for preuve in export.preuves_libres:
            lines += [f"0 @E{preuve['id']}@ _EVID"] + export.citation(preuve, 1)
    lines += export.notices_sources()
    notices = export.journal() if journal else []
    lines += notices + ["0 TRLR"]
    ecrire(lines, out_path, masque)
    return {"persons": len(export.base.persons), "masked": len(masque.vivants),
            "fams": len(export.base.valides), "sources": len(export.sources),
            "citations": export.n_citations, "journal": sum(ligne.startswith("0 ") for ligne in notices),
            "free": len(export.preuves_libres) if mask else 0}


def main() -> int:
    args = i18n.init(sys.argv[1:])
    options = {a for a in args if a.startswith("--")}
    fichiers = [a for a in args if not a.startswith("--")]
    if len(fichiers) != 2 or options - {"--complet", "--vivants", "--journal"}:
        print(tr("exp.help"), file=sys.stderr)
        return 2
    db_path, out_path = Path(fichiers[0]), Path(fichiers[1])
    if not db_path.is_file():  # sqlite3.connect créerait une base vide
        print(tr("exp.nodb", db=db_path), file=sys.stderr)
        return 2
    mask = "--vivants" not in options
    if not mask:
        print(tr("exp.warning.vivants"), file=sys.stderr)
    conn = sqlite3.connect(db_path)
    conn.row_factory = sqlite3.Row
    try:
        if "--complet" not in options:
            persons, fams = export_simple(conn, out_path, mask)
            print(tr("exp.done", persons=persons, fams=fams, out=out_path))
            return 0
        stats = export_complet(conn, db_path, out_path, mask, "--journal" in options)
        print(tr("exp.complet.done", out=out_path,
                 **{k: stats[k] for k in ("persons", "masked", "fams", "sources", "citations", "journal")}))
        if stats["free"]:
            print(tr("exp.free", n=stats["free"]))
        return 0
    except FuiteDetectee as fuite:
        print(fuite, file=sys.stderr)
        return 1
    finally:
        conn.close()


if __name__ == "__main__":
    sys.exit(main())
