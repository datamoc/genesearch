#!/usr/bin/env python3
"""Exporte la base d'enquête au format GEDCOM 7.0 (UTF-8, .ged ou archive .gdz).

Usage : python gedcom7_export.py <base.db> <sortie.ged|sortie.gdz> [--complet] [--vivants]

Les personnes probablement vivantes sont masquées par défaut (nom, dates, lieux, liens et
textes les nommant) ; --vivants désactive le masquage, pour un fichier local uniquement.

Différences clés avec GEDCOM 5.5.1 :
- En-tête minimal `1 GEDC / 2 VERS 7.0` (sans `CHAR` ni `FORM`, UTF-8 obligatoire).
- Pas de balise `CONC` (supprimée en 7.0) : seul `CONT` est utilisé pour les retours à la ligne.
- Échappement des `@` initiaux (`@@`) dans les valeurs texte non-pointeurs.
- Déclaration `1 SCHMA` dans `HEAD` pour les balises d'extension (`_CERT`, `_CLAIM`, etc.).
- Sortie `.gdz` : archive ZIP contenant `gedcom.ged` (sans médias externes par défaut).
"""
import argparse
import os
import re
import sqlite3
import sys
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from gedcom_masque import Masque  # noqa: E402
from gedcom_texte import (  # noqa: E402
    QUAY, TAGS, build_families, clean, identifiants, mariages_par_famille,
)
from i18n import tr  # noqa: E402

SCHEMA_EXT = [
    ("_CERT", "https://genesearch.local/ged7/cert"),
    ("_CLAIM", "https://genesearch.local/ged7/claim"),
    ("_READER", "https://genesearch.local/ged7/reader"),
    ("_NOTES", "https://genesearch.local/ged7/notes"),
    ("_URL", "https://genesearch.local/ged7/url"),
    ("_CONSULTED", "https://genesearch.local/ged7/consulted"),
    ("_ROOT", "https://genesearch.local/ged7/root"),
    ("_REFUTED", "https://genesearch.local/ged7/refuted"),
]


def _echapper(texte: str) -> str:
    """En GEDCOM 7.0, un '@' initial dans une valeur texte doit être doublé en '@@'."""
    return "@" + texte if texte.startswith("@") else texte


def ligne_texte_g7(niveau: int, tag: str, texte) -> list:
    """Émet une valeur texte conforme GEDCOM 7.0 (CONT uniquement, jamais CONC)."""
    texte = re.sub(r"\r\n?|[\x0b\x0c\x85\u2028\u2029]", "\n", str(texte or "")).strip()
    if not texte:
        return []
    lignes = []
    for i, paragraphe in enumerate(texte.split("\n")):
        val = _echapper(paragraphe)
        if i == 0:
            lignes.append(f"{niveau} {tag} {val}")
        else:
            lignes.append(f"{niveau + 1} CONT {val}")
    return lignes


def _entete(complet: bool) -> list:
    lines = [
        "0 HEAD",
        "1 GEDC",
        "2 VERS 7.0",
        "1 SOUR genesearch",
        "2 NAME recherche-genealogique",
    ]
    if complet:
        lines.append("1 SCHMA")
        for tag, uri in SCHEMA_EXT:
            lines.append(f"2 TAG {tag} {uri}")
    return lines


def _chemin_base(conn) -> str:
    return next(r[2] for r in conn.execute("PRAGMA database_list") if r[1] == "main")


def _ecrire_sortie(lines: list, out_path: Path, masque: Masque) -> None:
    """Écrit le fichier (ou archive .gdz), contrôle les fuites de vivants, puis met en place."""
    out_path = Path(out_path)
    contenu = "\n".join(lines) + "\n"
    est_gdz = out_path.suffix.lower() == ".gdz"
    tmp_ged = out_path.with_name(out_path.name + ".check.ged")
    tmp_out = out_path.with_name(out_path.name + ".provisoire")
    try:
        tmp_ged.write_text(contenu, encoding="utf-8", newline="\n")
        masque.controler(tmp_ged)
        if est_gdz:
            with zipfile.ZipFile(tmp_out, "w", compression=zipfile.ZIP_DEFLATED) as zf:
                zf.writestr("gedcom.ged", contenu.encode("utf-8"))
        else:
            tmp_out.write_bytes(contenu.encode("utf-8"))
        os.replace(tmp_out, out_path)
    finally:
        tmp_ged.unlink(missing_ok=True)
        tmp_out.unlink(missing_ok=True)


def _lignes_nom(p) -> list:
    given = clean(p["given_names"]).replace("/", "-")
    surname = clean(p["surname"]).replace("/", "-")
    if not (given or surname):
        given = clean(p["full_name"]).replace("/", "-")
    lines = ligne_texte_g7(1, "NAME", f"{given} /{surname}/")
    if given:
        lines += ligne_texte_g7(2, "GIVN", given)
    if surname:
        lines += ligne_texte_g7(2, "SURN", surname)
    return lines


def _lignes_date_lieu(e, masque: Masque) -> list:
    return (
        ligne_texte_g7(2, "DATE", masque.texte(clean(e["date"])))
        + ligne_texte_g7(2, "PLAC", masque.texte(clean(e["place"])))
    )


def _citation_g7(preuve, niveau: int, masque: Masque) -> list:
    n = niveau + 1
    cert = (preuve["certainty"] or "B").strip().upper()
    notes = preuve["notes"] or ""
    refutee = notes.lstrip().upper().startswith(("[RÉFUTÉ", "[REFUTE"))
    corps = " ".join(x for x in (
        preuve["claim"],
        f"({preuve['reader']})" if preuve["reader"] else "",
        notes,
    ) if x)
    if masque.nomme_un_vivant(corps):
        corps = tr("exp.masked.note")
    lines = [f"{niveau} SOUR @S{preuve['source_id']}@"] if preuve["source_id"] else [f"{niveau} SOUR @VOID@"]
    lines.append(f"{n} QUAY {QUAY.get(cert, '2')}")
    lines += ligne_texte_g7(n, "_CERT", cert)
    if preuve["claim"]:
        lines += ligne_texte_g7(n, "_CLAIM", masque.texte(preuve["claim"]))
    if preuve["reader"]:
        lines += ligne_texte_g7(n, "_READER", masque.texte(preuve["reader"]))
    if notes:
        lines += ligne_texte_g7(n, "_NOTES", masque.texte(notes))
    if refutee:
        lines.append(f"{n} _REFUTED Y")
    if corps:
        lines += ligne_texte_g7(n, "NOTE", corps)
    return lines


def exporter_gedcom7(conn, out_path: Path, complet: bool = False, mask: bool = True) -> tuple:
    masque = Masque(_chemin_base(conn), mask)
    persons = {r["id"]: dict(r) for r in conn.execute("SELECT * FROM persons ORDER BY id")}
    evenements = {}
    for r in conn.execute("SELECT * FROM events ORDER BY id"):
        evenements.setdefault(r["person_id"], []).append(dict(r))
    fams = build_families(conn)
    mariages, mariages_restants = mariages_par_famille(fams, evenements)
    refs = identifiants(persons)

    valides, fams_of, famc_of = {}, {}, {}
    for i, (members, children) in enumerate(fams, 1):
        membres = [m for m in members if m not in masque.vivants]
        enfants = [c for c in children if c not in masque.vivants]
        if not membres and not enfants:
            continue
        valides[i] = (membres, enfants)
        for m in membres:
            fams_of.setdefault(m, []).append(i)
        for c in enfants:
            famc_of.setdefault(c, []).append(i)

    preuves_event = {}
    sources = {}
    racine = None
    if complet:
        sources = {r["id"]: dict(r) for r in conn.execute("SELECT * FROM sources ORDER BY id")}
        for row in map(dict, conn.execute("SELECT * FROM evidence WHERE event_id IS NOT NULL ORDER BY id")):
            preuves_event.setdefault(row["event_id"], []).append(row)
        try:
            row = conn.execute("SELECT valeur FROM parametres WHERE cle='racine_person_id'").fetchone()
            racine = int(row["valeur"]) if row and row["valeur"] else None
        except (sqlite3.OperationalError, ValueError):
            racine = None

    lines = _entete(complet)

    for pid, p in persons.items():
        ref = refs[pid]
        lines.append(f"0 {ref} INDI")
        if pid in masque.vivants:
            lines.append(f"1 NAME {tr('exp.masked.name')}")
            continue
        lines += _lignes_nom(p)
        if p["sex"]:
            lines.append(f"1 SEX {p['sex']}")
        if complet and racine == pid:
            lines.append("1 _ROOT Y")
        for e in evenements.get(pid, []):
            tag = TAGS.get(e["kind"])
            if e["id"] in mariages_restants or (complet and not tag and e["kind"] != "mariage"):
                lines += ["1 EVEN", f"2 TYPE {e['kind']}"]
                if e["details"]:
                    lines += ligne_texte_g7(2, "NOTE", masque.texte(e["details"]))
            elif not tag:
                continue
            else:
                metier = ligne_texte_g7(1, tag, masque.texte(e["details"])) if tag == "OCCU" else []
                lines += metier or [f"1 {tag}"]
                if tag != "OCCU" and complet and e["details"]:
                    lines += ligne_texte_g7(2, "NOTE", masque.texte(e["details"]))
            lines += _lignes_date_lieu(e, masque)
            if complet:
                for pr in preuves_event.get(e["id"], []):
                    lines += _citation_g7(pr, 2, masque)
        lines += [f"1 FAMS @F{f}@" for f in fams_of.get(pid, [])]
        lines += [f"1 FAMC @F{f}@" for f in famc_of.get(pid, [])]
        lines += ligne_texte_g7(1, "NOTE", masque.texte(p["notes"]))

    for i, (membres, enfants) in valides.items():
        lines.append(f"0 @F{i}@ FAM")
        for m in membres:
            role = "WIFE" if persons[m]["sex"] == "F" else "HUSB"
            lines.append(f"1 {role} {refs[m]}")
        for c in enfants:
            lines.append(f"1 CHIL {refs[c]}")
        if len(membres) == 2:
            for groupe in mariages.get(i, []):
                lines.append("1 MARR")
                lines += _lignes_date_lieu(groupe[0], masque)
                if complet:
                    seen_ev = set()
                    for ev in groupe:
                        if ev["id"] in seen_ev:
                            continue
                        seen_ev.add(ev["id"])
                        for pr in preuves_event.get(ev["id"], []):
                            lines += _citation_g7(pr, 2, masque)

    if complet:
        for sid, s in sources.items():
            lines.append(f"0 @S{sid}@ SOUR")
            lines += ligne_texte_g7(1, "TITL", masque.texte(s["label"]))
            if s["reference"]:
                lines += ligne_texte_g7(1, "ABBR", masque.texte(s["reference"]))
            if s["url"]:
                lines += ligne_texte_g7(1, "_URL", masque.texte(s["url"]))
            if s["consulted"]:
                lines += ligne_texte_g7(1, "_CONSULTED", s["consulted"])
            if s["local_file"] and not masque.nomme_un_vivant(s["local_file"]):
                lines += ["1 OBJE", f"2 FILE {s['local_file']}"]

    lines.append("0 TRLR")
    _ecrire_sortie(lines, out_path, masque)
    return len(persons), len(valides)


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description="Exporte une base SQLite vers GEDCOM 7.0 (.ged ou .gdz).")
    parser.add_argument("db", help="Chemin vers la base SQLite")
    parser.add_argument("out", help="Fichier de sortie (.ged ou .gdz)")
    parser.add_argument("--complet", action="store_true", help="Inclure sources, preuves et extensions _...")
    parser.add_argument("--vivants", action="store_true", help="Ne pas masquer les personnes probablement vivantes")
    args = parser.parse_args(argv)

    db_path = Path(args.db)
    if not db_path.exists():
        print(f"Base introuvable : {db_path}", file=sys.stderr)
        return 1
    conn = sqlite3.connect(str(db_path))
    conn.row_factory = sqlite3.Row
    try:
        n_p, n_f = exporter_gedcom7(conn, Path(args.out), complet=args.complet, mask=not args.vivants)
    finally:
        conn.close()
    print(f"Export GEDCOM 7.0 écrit : {args.out} ({n_p} personnes, {n_f} familles).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
