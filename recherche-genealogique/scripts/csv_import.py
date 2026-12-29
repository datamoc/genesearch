#!/usr/bin/env python3
"""Importe un fichier CSV d'arbre généalogique dans la base d'enquête SQLite.

Usage : python csv_import.py <entree.csv> <base.db> [--label "..."] [--ajouter]

Détecte automatiquement le séparateur (',' ou ';') et l'encodage (UTF-8, UTF-8-BOM, CP1252, Latin-1).
Accepte les colonnes produites par csv_export.py (id, given_names, surname, sex, birth_date,
birth_place, baptism_date, baptism_place, death_date, death_place, burial_date, burial_place,
occupation, father_id, mother_id, spouse_ids, marriage_date, marriage_place, notes).

Tout fait importé est classé niveau B par défaut.
"""
import argparse
import csv
import io
import sqlite3
import sys
from pathlib import Path

from schema_utils import ensure_current_schema

SCHEMA_PATH = Path(__file__).parent / "schema.sql"


class CsvImportError(Exception):
    """Le fichier CSV ne peut pas être importé."""


def _lire_texte(path: Path) -> str:
    raw = path.read_bytes()
    for enc in ("utf-8-sig", "cp1252", "latin-1"):
        try:
            return raw.decode(enc)
        except UnicodeDecodeError:
            continue
    return raw.decode("latin-1", errors="replace")


def _detecter_separateur(texte: str) -> str:
    premiere = texte.splitlines()[0] if texte.splitlines() else ""
    return ";" if premiere.count(";") > premiere.count(",") else ","


def _norm(row: dict, *cles: str) -> str:
    for c in cles:
        val = row.get(c)
        if val is not None and val.strip():
            return val.strip()
    return ""


def importer_csv(csv_path: Path, db_path: Path, label: str = None, ajouter: bool = False) -> tuple:
    if not ajouter and db_path.exists():
        raise CsvImportError(f"La base existe déjà : {db_path} (utilisez --ajouter pour compléter).")

    texte = _lire_texte(csv_path)
    if not texte.strip():
        raise CsvImportError("Le fichier CSV est vide.")
    sep = _detecter_separateur(texte)
    reader = csv.DictReader(io.StringIO(texte), delimiter=sep)
    if not reader.fieldnames:
        raise CsvImportError("En-tête CSV introuvable.")
    rows = [dict((k.strip().lower(), (v or "").strip()) for k, v in r.items() if k) for r in reader]
    if not rows:
        raise CsvImportError("Aucune ligne de personne dans le fichier CSV.")

    label = label or f"Import CSV ({csv_path.name})"
    conn = sqlite3.connect(str(db_path))
    try:
        ensure_current_schema(
            conn, SCHEMA_PATH.read_text(encoding="utf-8"), CsvImportError
        )
        cur = conn.cursor()

        cur.execute(
            "INSERT INTO sources(label, local_file, consulted) VALUES (?,?,date('now'))",
            (label, str(csv_path)),
        )
        src_id = cur.lastrowid

        id_map = {}
        n_events = 0
        n_rel = 0

        for idx, row in enumerate(rows, 1):
            ext_id = _norm(row, "id", "person_id") or f"ROW{idx}"
            given = _norm(row, "given_names", "first_name", "prenom", "prénoms")
            surname = _norm(row, "surname", "last_name", "nom")
            full = _norm(row, "full_name", "nom_complet") or " ".join(x for x in (given, surname) if x) or ext_id
            sex = _norm(row, "sex", "gender", "sexe").upper()
            sex = sex if sex in ("M", "F", "U") else None
            notes = _norm(row, "notes", "note") or None

            cur.execute(
                "INSERT INTO persons(gedcom_id, full_name, given_names, surname, sex, notes) VALUES (?,?,?,?,?,?)",
                (ext_id, full, given or None, surname or None, sex, notes),
            )
            pid = cur.lastrowid
            id_map[ext_id] = pid

            event_specs = [
                ("naissance", _norm(row, "birth_date"), _norm(row, "birth_place"), None),
                ("baptême", _norm(row, "baptism_date"), _norm(row, "baptism_place"), None),
                ("décès", _norm(row, "death_date"), _norm(row, "death_place"), None),
                ("inhumation", _norm(row, "burial_date"), _norm(row, "burial_place"), None),
                ("mariage", _norm(row, "marriage_date"), _norm(row, "marriage_place"), None),
            ]
            for kind, d, p, det in event_specs:
                if d or p or det:
                    cur.execute(
                        "INSERT INTO events(person_id, kind, date, place, details) VALUES (?,?,?,?,?)",
                        (pid, kind, d or None, p or None, det),
                    )
                    ev_id = cur.lastrowid
                    n_events += 1
                    cur.execute(
                        "INSERT INTO evidence(claim, event_id, source_id, certainty, reader) VALUES (?,?,?,?,?)",
                        (f"{kind} de {full}", ev_id, src_id, "B", "import csv"),
                    )
            occ = _norm(row, "occupation", "profession")
            if occ:
                cur.execute(
                    "INSERT INTO events(person_id, kind, details) VALUES (?,?,?)",
                    (pid, "profession", occ),
                )
                ev_id = cur.lastrowid
                n_events += 1
                cur.execute(
                    "INSERT INTO evidence(claim, event_id, source_id, certainty, reader) VALUES (?,?,?,?,?)",
                    (f"profession de {full}", ev_id, src_id, "B", "import csv"),
                )

        seen_spouses = set()
        for idx, row in enumerate(rows, 1):
            ext_id = _norm(row, "id", "person_id") or f"ROW{idx}"
            pid = id_map.get(ext_id)
            if not pid:
                continue
            for par_key in ("father_id", "mother_id"):
                par_ext = _norm(row, par_key)
                if par_ext and par_ext in id_map:
                    cur.execute(
                        "INSERT INTO relations(person_a, person_b, kind) VALUES (?,?,?)",
                        (id_map[par_ext], pid, "parent"),
                    )
                    n_rel += 1
            raw_spouses = _norm(row, "spouse_ids", "spouse_id")
            if raw_spouses:
                for sp_ext in [s.strip() for s in raw_spouses.replace(",", ";").split(";") if s.strip()]:
                    sp_pid = id_map.get(sp_ext)
                    if not sp_pid:
                        continue
                    pair = tuple(sorted((pid, sp_pid)))
                    if pair in seen_spouses:
                        continue
                    seen_spouses.add(pair)
                    cur.execute(
                        "INSERT INTO relations(person_a, person_b, kind) VALUES (?,?,?)",
                        (pair[0], pair[1], "époux"),
                    )
                    n_rel += 1

        conn.commit()
    finally:
        conn.close()
    return len(id_map), n_events, n_rel


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description="Importe un CSV d'arbre généalogique dans SQLite.")
    parser.add_argument("csv_file", help="Fichier CSV d'entrée")
    parser.add_argument("db", help="Base SQLite de destination")
    parser.add_argument("--label", help="Nom de la source d'import")
    parser.add_argument("--ajouter", action="store_true", help="Ajouter dans une base existante")
    args = parser.parse_args(argv)

    try:
        n_p, n_e, n_r = importer_csv(Path(args.csv_file), Path(args.db), label=args.label, ajouter=args.ajouter)
    except CsvImportError as exc:
        print(f"Erreur : {exc}", file=sys.stderr)
        return 2
    print(f"Import CSV OK : {n_p} personnes, {n_e} événements, {n_r} relations.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
