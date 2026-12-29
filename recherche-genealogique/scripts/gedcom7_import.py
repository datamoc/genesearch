#!/usr/bin/env python3
"""Importe un fichier GEDCOM 7.0 (.ged ou archive .gdz) dans la base d'enquête SQLite.

Usage : python gedcom7_import.py <entree.ged|entree.gdz> <base.db> [--label "..."] [--restaurer] [--ajouter]

Tout fait importé est classé niveau B par défaut.
--restaurer relit les niveaux de certitude et champs _CERT/_CLAIM/_READER/_NOTES issus de gedcom7_export.py --complet.
Les pointeurs @VOID@ (spécifiques à GEDCOM 7.0) et l'échappement '@@' sont gérés proprement.
"""
import argparse
import re
import sqlite3
import sys
import zipfile
from collections import Counter
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from gedcom_import import EVENT_KINDS, ImportImpossible, child, first, values  # noqa: E402
from schema_utils import ensure_current_schema  # noqa: E402

SCHEMA_PATH = Path(__file__).parent / "schema.sql"
LINE_RE = re.compile(r"^\s*(\d+)\s+(@[^@]+@\s+)?([A-Za-z0-9_]+)(?: (.*))?$")
PTR_RE = re.compile(r"^@[^@\s]+@$")


def _unescape_g7(value: str) -> str:
    return value[1:] if value.startswith("@@") else value


def lire_gedcom7(path: Path) -> str:
    path = Path(path)
    if path.suffix.lower() == ".gdz":
        with zipfile.ZipFile(path, "r") as zf:
            if "gedcom.ged" not in zf.namelist():
                raise ImportImpossible("Archive .gdz invalide : gedcom.ged absent.")
            raw = zf.read("gedcom.ged")
        return raw.decode("utf-8-sig")
    raw = path.read_bytes()
    return raw.decode("utf-8-sig")


def parse_records_g7(text: str) -> list:
    """Parse GEDCOM 7.0 (CONT autorisé, @@ déséchappé ; CONC ignoré car supprimé en 7.0)."""
    root = {"level": -1, "tag": "ROOT", "value": "", "xref": None, "children": []}
    stack = [root]
    for line in re.split(r"\r\n|\r|\n", text):
        if not line.strip():
            continue
        m = LINE_RE.match(line)
        if not m:
            continue
        level = int(m[1])
        xref = (m[2] or "").strip() or None
        tag = m[3]
        raw_val = m[4] if m[4] is not None else ""
        if tag == "CONT" and stack[-1]["level"] < level:
            stack[-1]["value"] += "\n" + _unescape_g7(raw_val)
            continue
        value = raw_val if PTR_RE.match(raw_val.strip()) else _unescape_g7(raw_val)
        node = {"level": level, "tag": tag, "value": value, "xref": xref, "children": []}
        while stack[-1]["level"] >= level:
            stack.pop()
        stack[-1]["children"].append(node)
        stack.append(node)
    return root["children"]


def _verifier(records: list) -> None:
    if not any(r["tag"] == "INDI" for r in records):
        raise ImportImpossible("Aucun enregistrement INDI trouvé dans le fichier GEDCOM 7.0.")
    doubles = [x for x, n in Counter(r["xref"] for r in records if r["xref"]).items() if n > 1]
    if doubles:
        raise ImportImpossible(f"Identifiants dupliqués : {', '.join(sorted(doubles)[:5])}")


def _split_name(raw_name: str, indi_node: dict) -> tuple:
    givn = first(child(indi_node, "NAME") or {"children": []}, "GIVN")
    surn = first(child(indi_node, "NAME") or {"children": []}, "SURN")
    m = re.match(r"^(.*?)\s*/(.*?)/\s*(.*)$", raw_name or "")
    if m:
        given = givn or " ".join(m[1].split()) or None
        surname = surn or " ".join(m[2].split()) or None
        full = " ".join(x for x in (given or "", surname or "") if x) or raw_name.strip()
        return full, given, surname
    clean_val = " ".join((raw_name or "").split())
    return clean_val or "?", givn, surn


def _creer_schema_si_besoin(conn) -> None:
    ensure_current_schema(
        conn, SCHEMA_PATH.read_text(encoding="utf-8"), ImportImpossible
    )


def importer_gedcom7(ged_path: Path, db_path: Path, label: str = None,
                     restaurer: bool = False, ajouter: bool = False) -> tuple:
    text = lire_gedcom7(ged_path)
    records = parse_records_g7(text)
    _verifier(records)

    label = label or f"Import GEDCOM 7.0 ({ged_path.name})"
    if not ajouter and db_path.exists():
        raise ImportImpossible(f"La base existe déjà : {db_path} (utilisez --ajouter pour compléter).")

    conn = sqlite3.connect(str(db_path))
    try:
        _creer_schema_si_besoin(conn)
        cur = conn.cursor()

        cur.execute(
            "INSERT INTO sources(label, local_file, consulted) VALUES (?,?,date('now'))",
            (label, str(ged_path)),
        )
        default_src_id = cur.lastrowid

        sour_map = {}
        for r in records:
            if r["tag"] == "SOUR" and r["xref"]:
                titl = first(r, "TITL") or first(r, "ABBR") or r["xref"]
                abbr = first(r, "ABBR")
                url = first(r, "_URL")
                consulted = first(r, "_CONSULTED")
                fichiers = [f for o in r["children"] if o["tag"] == "OBJE" for f in values(o, "FILE")]
                cur.execute(
                    "INSERT INTO sources(label, url, reference, local_file, consulted) VALUES (?,?,?,?,?)",
                    (titl, url, abbr, "; ".join(fichiers) or None, consulted),
                )
                sour_map[r["xref"]] = cur.lastrowid

        person_ids = {}
        n_events = 0
        n_rel = 0
        racine_id = None
        skipped = Counter()

        for r in records:
            if r["tag"] != "INDI":
                continue
            xref = r["xref"]
            raw_name = first(r, "NAME") or ""
            full, given, surname = _split_name(raw_name, r)
            sex = first(r, "SEX")
            if sex not in ("M", "F", "X", "U", None):
                sex = None
            notes = "\n".join(values(r, "NOTE")) or None
            cur.execute(
                "INSERT INTO persons(gedcom_id, full_name, given_names, surname, sex, notes) VALUES (?,?,?,?,?,?)",
                (xref, full, given, surname, sex, notes),
            )
            pid = cur.lastrowid
            person_ids[xref] = pid
            if restaurer and first(r, "_ROOT") == "Y":
                racine_id = pid

            for c in r["children"]:
                tag = c["tag"]
                if tag in EVENT_KINDS or tag == "EVEN":
                    kind = (first(c, "TYPE") or "autre") if tag == "EVEN" else EVENT_KINDS[tag]
                    date_val = first(c, "DATE")
                    place_val = first(c, "PLAC")
                    val_txt = "" if c["value"].strip() in ("", "Y") else c["value"].strip()
                    note_txt = "\n".join(values(c, "NOTE"))
                    details = "\n".join(x for x in (val_txt, note_txt) if x) or None
                    cur.execute(
                        "INSERT INTO events(person_id, kind, date, place, details) VALUES (?,?,?,?,?)",
                        (pid, kind, date_val, place_val, details),
                    )
                    ev_id = cur.lastrowid
                    n_events += 1
                    _inserer_preuves(cur, c, ev_id, full, kind, default_src_id, sour_map, restaurer)
                elif tag not in ("NAME", "SEX", "NOTE", "FAMS", "FAMC", "_ROOT", "SOUR"):
                    skipped[f"INDI.{tag}"] += 1

        for r in records:
            if r["tag"] != "FAM":
                continue
            parents = []
            children = []
            for c in r["children"]:
                val = c["value"].strip()
                if val == "@VOID@":
                    continue
                if c["tag"] in ("HUSB", "WIFE") and val in person_ids:
                    parents.append(person_ids[val])
                elif c["tag"] == "CHIL" and val in person_ids:
                    children.append(person_ids[val])
            if len(parents) == 2:
                cur.execute(
                    "INSERT INTO relations(person_a, person_b, kind) VALUES (?,?,?)",
                    (parents[0], parents[1], "époux"),
                )
                n_rel += 1
            for p_id in parents:
                for ch_id in children:
                    cur.execute(
                        "INSERT INTO relations(person_a, person_b, kind) VALUES (?,?,?)",
                        (p_id, ch_id, "parent"),
                    )
                    n_rel += 1
            for c in r["children"]:
                if c["tag"] == "MARR":
                    date_val = first(c, "DATE")
                    place_val = first(c, "PLAC")
                    details = "\n".join(values(c, "NOTE")) or None
                    for p_id in parents:
                        cur.execute(
                            "INSERT INTO events(person_id, kind, date, place, details) VALUES (?,?,?,?,?)",
                            (p_id, "mariage", date_val, place_val, details),
                        )
                        ev_id = cur.lastrowid
                        n_events += 1
                        _inserer_preuves(cur, c, ev_id, "union", "mariage", default_src_id, sour_map, restaurer)

        if racine_id is not None:
            cur.execute(
                "INSERT OR REPLACE INTO parametres(cle, valeur) VALUES ('racine_person_id', ?)",
                (str(racine_id),),
            )

        conn.commit()
    finally:
        conn.close()
    return len(person_ids), n_events, n_rel, dict(skipped)


def _inserer_preuves(cur, node, ev_id, who, kind, default_src_id, sour_map, restaurer: bool) -> None:
    sours = [c for c in node["children"] if c["tag"] == "SOUR"]
    if not sours or not restaurer:
        cur.execute(
            "INSERT INTO evidence(claim, event_id, source_id, certainty, reader) VALUES (?,?,?,?,?)",
            (f"{kind} de {who}", ev_id, default_src_id, "B", "import gedcom7"),
        )
        return
    for s in sours:
        ptr = s["value"].strip()
        src_id = sour_map.get(ptr, default_src_id) if ptr and ptr != "@VOID@" else default_src_id
        cert = (first(s, "_CERT") or "B").strip().upper()
        if cert not in ("A", "B", "C"):
            cert = "B"
        claim = first(s, "_CLAIM") or f"{kind} de {who}"
        reader = first(s, "_READER") or "import gedcom7"
        notes = first(s, "_NOTES")
        cur.execute(
            "INSERT INTO evidence(claim, event_id, source_id, certainty, reader, notes) VALUES (?,?,?,?,?,?)",
            (claim, ev_id, src_id, cert, reader, notes),
        )


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description="Importe un GEDCOM 7.0 (.ged ou .gdz) dans une base SQLite.")
    parser.add_argument("ged", help="Fichier d'entrée (.ged ou .gdz)")
    parser.add_argument("db", help="Base SQLite de destination")
    parser.add_argument("--label", help="Nom de la source d'import")
    parser.add_argument("--restaurer", action="store_true", help="Restaurer les niveaux et métadonnées _...")
    parser.add_argument("--ajouter", action="store_true", help="Ajouter dans une base existante")
    args = parser.parse_args(argv)

    try:
        n_p, n_e, n_r, skipped = importer_gedcom7(
            Path(args.ged), Path(args.db), label=args.label,
            restaurer=args.restaurer, ajouter=args.ajouter,
        )
    except ImportImpossible as exc:
        print(f"Erreur : {exc}", file=sys.stderr)
        return 2
    print(f"Import GEDCOM 7.0 OK : {n_p} personnes, {n_e} événements, {n_r} relations.")
    if skipped:
        print(f"Balises ignorées (non silencieuses) : {skipped}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
