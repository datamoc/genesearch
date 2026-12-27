#!/usr/bin/env python3
"""Exporte la base d'enquête vers un fichier CSV d'arbre généalogique (UTF-8).

Usage : python csv_export.py <base.db> <sortie.csv> [--separateur ,|;] [--vivants]

Colonnes exportées :
id, given_names, surname, sex, birth_date, birth_place, baptism_date, baptism_place,
death_date, death_place, burial_date, burial_place, occupation, father_id, mother_id,
spouse_ids, marriage_date, marriage_place, notes.

Les personnes probablement vivantes sont masquées par défaut ; --vivants désactive le masquage
pour un fichier local uniquement.
"""
import argparse
import csv
import io
import os
import sqlite3
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from gedcom_masque import FuiteDetectee, Masque  # noqa: E402
from gedcom_texte import clean  # noqa: E402
from i18n import tr  # noqa: E402

COLONNES = [
    "id", "given_names", "surname", "sex",
    "birth_date", "birth_place", "baptism_date", "baptism_place",
    "death_date", "death_place", "burial_date", "burial_place",
    "occupation", "father_id", "mother_id", "spouse_ids",
    "marriage_date", "marriage_place", "notes",
]


def _chemin_base(conn) -> str:
    return next(r[2] for r in conn.execute("PRAGMA database_list") if r[1] == "main")


def _controler_csv(texte: str, sep: str, masque: Masque) -> None:
    if not masque.motif:
        return
    reader = csv.DictReader(io.StringIO(texte), delimiter=sep)
    fuites = []
    for row in reader:
        for col, val in row.items():
            if col in ("given_names", "surname") or not val:
                continue
            if masque.nomme_un_vivant(val):
                fuites.append(col)
    if fuites:
        raise FuiteDetectee(tr("exp.leak", n=len(fuites), where=", ".join(sorted(set(fuites)))))


def exporter_csv(conn, out_path: Path, sep: str = ",", mask: bool = True) -> int:
    masque = Masque(_chemin_base(conn), mask)
    persons = {r["id"]: dict(r) for r in conn.execute("SELECT * FROM persons ORDER BY id")}
    events_by_person = {}
    for r in conn.execute("SELECT * FROM events ORDER BY id"):
        events_by_person.setdefault(r["person_id"], []).append(dict(r))

    parents_of = {}
    spouses_of = {}
    for r in conn.execute("SELECT person_a, person_b, kind FROM relations ORDER BY id"):
        if r["kind"] == "parent":
            parents_of.setdefault(r["person_b"], []).append(r["person_a"])
        elif r["kind"] in ("époux", "union"):
            a, b = r["person_a"], r["person_b"]
            if b not in spouses_of.setdefault(a, []):
                spouses_of[a].append(b)
            if a not in spouses_of.setdefault(b, []):
                spouses_of[b].append(a)

    def first_event(pid: int, kind: str):
        for e in events_by_person.get(pid, []):
            if e["kind"] == kind:
                return e
        return None

    buf = io.StringIO()
    writer = csv.DictWriter(buf, fieldnames=COLONNES, delimiter=sep, lineterminator="\n")
    writer.writeheader()

    for pid, p in persons.items():
        if pid in masque.vivants:
            writer.writerow({"id": f"I{pid}", "given_names": tr("exp.masked.name")})
            continue
        father_id, mother_id = "", ""
        for par in parents_of.get(pid, []):
            if par in masque.vivants or par not in persons:
                continue
            sex = (persons[par]["sex"] or "").upper()
            if sex == "F" and not mother_id:
                mother_id = f"I{par}"
            elif sex == "M" and not father_id:
                father_id = f"I{par}"
            elif not father_id:
                father_id = f"I{par}"
            elif not mother_id:
                mother_id = f"I{par}"

        spouses = [f"I{s}" for s in spouses_of.get(pid, []) if s not in masque.vivants and s in persons]
        ev_b = first_event(pid, "naissance")
        ev_ba = first_event(pid, "baptême")
        ev_d = first_event(pid, "décès")
        ev_bu = first_event(pid, "inhumation")
        ev_m = first_event(pid, "mariage")
        occus = [masque.texte(clean(e["details"])) for e in events_by_person.get(pid, [])
                 if e["kind"] == "profession" and e["details"]]

        writer.writerow({
            "id": f"I{pid}",
            "given_names": clean(p["given_names"]) or (clean(p["full_name"]) if not clean(p["surname"]) else ""),
            "surname": clean(p["surname"]),
            "sex": (p["sex"] or "").upper(),
            "birth_date": masque.texte(clean(ev_b["date"])) if ev_b else "",
            "birth_place": masque.texte(clean(ev_b["place"])) if ev_b else "",
            "baptism_date": masque.texte(clean(ev_ba["date"])) if ev_ba else "",
            "baptism_place": masque.texte(clean(ev_ba["place"])) if ev_ba else "",
            "death_date": masque.texte(clean(ev_d["date"])) if ev_d else "",
            "death_place": masque.texte(clean(ev_d["place"])) if ev_d else "",
            "burial_date": masque.texte(clean(ev_bu["date"])) if ev_bu else "",
            "burial_place": masque.texte(clean(ev_bu["place"])) if ev_bu else "",
            "occupation": "; ".join(x for x in occus if x),
            "father_id": father_id,
            "mother_id": mother_id,
            "spouse_ids": ";".join(spouses),
            "marriage_date": masque.texte(clean(ev_m["date"])) if ev_m else "",
            "marriage_place": masque.texte(clean(ev_m["place"])) if ev_m else "",
            "notes": masque.texte(clean(p["notes"])),
        })

    texte = buf.getvalue()
    _controler_csv(texte, sep, masque)

    out_path = Path(out_path)
    tmp = out_path.with_name(out_path.name + ".provisoire")
    try:
        tmp.write_text(texte, encoding="utf-8", newline="\n")
        os.replace(tmp, out_path)
    finally:
        tmp.unlink(missing_ok=True)
    return len(persons)


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description="Exporte une base SQLite vers un CSV d'arbre généalogique.")
    parser.add_argument("db", help="Base SQLite")
    parser.add_argument("out", help="Fichier CSV de sortie")
    parser.add_argument("--separateur", default=",", choices=[",", ";"], help="Séparateur CSV (défaut: ,)")
    parser.add_argument("--vivants", action="store_true", help="Ne pas masquer les personnes probablement vivantes")
    args = parser.parse_args(argv)

    db_path = Path(args.db)
    if not db_path.exists():
        print(f"Base introuvable : {db_path}", file=sys.stderr)
        return 1
    conn = sqlite3.connect(str(db_path))
    conn.row_factory = sqlite3.Row
    try:
        n = exporter_csv(conn, Path(args.out), sep=args.separateur, mask=not args.vivants)
    finally:
        conn.close()
    print(f"Export CSV écrit : {args.out} ({n} personnes).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
