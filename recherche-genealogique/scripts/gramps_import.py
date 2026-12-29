#!/usr/bin/env python3
"""Importe un export Gramps XML (.gramps, .xml ou paquet .gpkg) dans la base d'enquête SQLite.

Usage : python gramps_import.py <entree.gramps|entree.xml|entree.gpkg> <base.db> [--label "..."] [--ajouter]

Tout fait importé est classé niveau B par défaut (un arbre secondaire n'est pas un acte lu).
Les espaces de noms Gramps XML 1.x sont gérés dynamiquement.
"""
import argparse
import gzip
import sqlite3
import sys
import tarfile
import xml.etree.ElementTree as ET
from pathlib import Path

from schema_utils import ensure_current_schema

SCHEMA_PATH = Path(__file__).parent / "schema.sql"
EVENT_MAP = {
    "birth": "naissance",
    "baptism": "baptême",
    "christening": "baptême",
    "death": "décès",
    "burial": "inhumation",
    "marriage": "mariage",
    "divorce": "divorce",
    "occupation": "profession",
    "residence": "résidence",
    "emigration": "émigration",
    "immigration": "immigration",
    "census": "recensement",
}


class GrampsImportError(Exception):
    """Le fichier Gramps ne peut pas être importé."""


def _local(tag: str) -> str:
    return tag.split("}", 1)[-1] if "}" in tag else tag


def _lire_xml(path: Path) -> bytes:
    path = Path(path)
    if path.suffix.lower() == ".gpkg":
        with tarfile.open(path, "r:*") as tf:
            for member in tf.getmembers():
                if member.name.endswith("data.gramps"):
                    data = tf.extractfile(member).read()
                    return gzip.decompress(data) if data[:2] == b"\x1f\x8b" else data
        raise GrampsImportError("Paquet .gpkg invalide : data.gramps absent.")
    raw = path.read_bytes()
    if raw[:2] == b"\x1f\x8b":
        return gzip.decompress(raw)
    return raw


def _texte_enfant(elem, nom: str) -> str:
    for c in elem:
        if _local(c.tag) == nom and c.text:
            return c.text.strip()
    return ""


def _extraire_date(ev_elem) -> str:
    for c in ev_elem:
        tag = _local(c.tag)
        if tag == "dateval":
            val = c.attrib.get("val", "").strip()
            t = c.attrib.get("type", "").lower()
            q = c.attrib.get("quality", "").lower()
            if not val:
                continue
            if t == "before":
                return f"BEF {val}"
            if t == "after":
                return f"AFT {val}"
            if q == "estimated":
                return f"ABT {val}"
            return val
        if tag == "datestr":
            val = c.attrib.get("val", "").strip()
            if val:
                return val
        if tag == "daterange":
            start = c.attrib.get("start", "").strip()
            stop = c.attrib.get("stop", "").strip()
            if start and stop:
                return f"BET {start} AND {stop}"
    return ""


def importer_gramps(gramps_path: Path, db_path: Path, label: str = None, ajouter: bool = False) -> tuple:
    raw = _lire_xml(gramps_path)
    try:
        root = ET.fromstring(raw)
    except ET.ParseError as exc:
        raise GrampsImportError(f"XML Gramps invalide : {exc}") from exc

    if not ajouter and db_path.exists():
        raise GrampsImportError(f"La base existe déjà : {db_path} (utilisez --ajouter pour compléter).")

    places = {}
    sources_xml = {}
    citations_xml = {}
    events_xml = {}
    people_xml = []
    families_xml = []

    for section in root:
        sec_tag = _local(section.tag)
        if sec_tag == "places":
            for p in section:
                if _local(p.tag) == "placeobj":
                    h = p.attrib.get("handle")
                    title = _texte_enfant(p, "ptitle")
                    if h and title:
                        places[h] = title
        elif sec_tag == "sources":
            for s in section:
                if _local(s.tag) == "source":
                    h = s.attrib.get("handle")
                    if h:
                        sources_xml[h] = (
                            _texte_enfant(s, "stitle") or s.attrib.get("id") or h,
                            _texte_enfant(s, "sabbrev") or None,
                        )
        elif sec_tag == "citations":
            for c in section:
                if _local(c.tag) == "citation":
                    h = c.attrib.get("handle")
                    sref = next((x.attrib.get("hlink") for x in c if _local(x.tag) == "sourceref"), None)
                    if h:
                        citations_xml[h] = sref
        elif sec_tag == "events":
            for e in section:
                if _local(e.tag) == "event":
                    h = e.attrib.get("handle")
                    if h:
                        events_xml[h] = e
        elif sec_tag == "people":
            people_xml = [p for p in section if _local(p.tag) == "person"]
        elif sec_tag == "families":
            families_xml = [f for f in section if _local(f.tag) == "family"]

    if not people_xml:
        raise GrampsImportError("Aucune personne trouvée dans le fichier Gramps.")

    label = label or f"Import Gramps ({gramps_path.name})"
    conn = sqlite3.connect(str(db_path))
    try:
        ensure_current_schema(
            conn, SCHEMA_PATH.read_text(encoding="utf-8"), GrampsImportError
        )
        cur = conn.cursor()

        cur.execute(
            "INSERT INTO sources(label, local_file, consulted) VALUES (?,?,date('now'))",
            (label, str(gramps_path)),
        )
        default_src = cur.lastrowid

        sour_map = {}
        for sh, (titl, abbr) in sources_xml.items():
            cur.execute(
                "INSERT INTO sources(label, reference, local_file) VALUES (?,?,?)",
                (titl, abbr, str(gramps_path)),
            )
            sour_map[sh] = cur.lastrowid

        def src_for_event(ev_elem) -> int:
            for x in ev_elem:
                if _local(x.tag) == "citationref":
                    ch = x.attrib.get("hlink")
                    sh = citations_xml.get(ch)
                    if sh in sour_map:
                        return sour_map[sh]
            return default_src

        person_ids = {}
        n_events = 0
        n_rel = 0

        for p in people_xml:
            ph = p.attrib.get("handle")
            gid = p.attrib.get("id") or ph
            gender = _texte_enfant(p, "gender").upper()
            sex = gender if gender in ("M", "F", "U") else None
            given, surname = "", ""
            for c in p:
                if _local(c.tag) == "name":
                    given = _texte_enfant(c, "first")
                    surname = _texte_enfant(c, "surname")
                    break
            full = " ".join(x for x in (given, surname) if x) or "?"
            cur.execute(
                "INSERT INTO persons(gedcom_id, full_name, given_names, surname, sex) VALUES (?,?,?,?,?)",
                (gid, full, given or None, surname or None, sex),
            )
            pid = cur.lastrowid
            if ph:
                person_ids[ph] = pid

            for c in p:
                if _local(c.tag) == "eventref":
                    eh = c.attrib.get("hlink")
                    ev = events_xml.get(eh)
                    if ev is None:
                        continue
                    raw_type = _texte_enfant(ev, "type")
                    kind = EVENT_MAP.get(raw_type.lower(), raw_type or "autre")
                    date_val = _extraire_date(ev) or None
                    pref = next((x.attrib.get("hlink") for x in ev if _local(x.tag) == "place"), None)
                    place_val = places.get(pref) if pref else None
                    desc = _texte_enfant(ev, "description") or None
                    cur.execute(
                        "INSERT INTO events(person_id, kind, date, place, details) VALUES (?,?,?,?,?)",
                        (pid, kind, date_val, place_val, desc),
                    )
                    ev_id = cur.lastrowid
                    n_events += 1
                    cur.execute(
                        "INSERT INTO evidence(claim, event_id, source_id, certainty, reader) VALUES (?,?,?,?,?)",
                        (f"{kind} de {full}", ev_id, src_for_event(ev), "B", "import gramps"),
                    )

        for f in families_xml:
            parents = []
            children = []
            fam_events = []
            for c in f:
                ct = _local(c.tag)
                if ct in ("father", "mother"):
                    h = c.attrib.get("hlink")
                    if h in person_ids:
                        parents.append(person_ids[h])
                elif ct == "childref":
                    h = c.attrib.get("hlink")
                    if h in person_ids:
                        children.append(person_ids[h])
                elif ct == "eventref":
                    h = c.attrib.get("hlink")
                    if h in events_xml:
                        fam_events.append(events_xml[h])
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
            for ev in fam_events:
                raw_type = _texte_enfant(ev, "type")
                kind = EVENT_MAP.get(raw_type.lower(), raw_type or "mariage")
                date_val = _extraire_date(ev) or None
                pref = next((x.attrib.get("hlink") for x in ev if _local(x.tag) == "place"), None)
                place_val = places.get(pref) if pref else None
                for p_id in parents:
                    cur.execute(
                        "INSERT INTO events(person_id, kind, date, place) VALUES (?,?,?,?)",
                        (p_id, kind, date_val, place_val),
                    )
                    ev_id = cur.lastrowid
                    n_events += 1
                    cur.execute(
                        "INSERT INTO evidence(claim, event_id, source_id, certainty, reader) VALUES (?,?,?,?,?)",
                        (f"{kind} d'union", ev_id, src_for_event(ev), "B", "import gramps"),
                    )

        conn.commit()
    finally:
        conn.close()
    return len(person_ids), n_events, n_rel


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description="Importe un Gramps XML (.gramps, .xml ou .gpkg) dans SQLite.")
    parser.add_argument("gramps", help="Fichier d'entrée (.gramps, .xml ou .gpkg)")
    parser.add_argument("db", help="Base SQLite de destination")
    parser.add_argument("--label", help="Nom de la source d'import")
    parser.add_argument("--ajouter", action="store_true", help="Ajouter dans une base existante")
    args = parser.parse_args(argv)

    try:
        n_p, n_e, n_r = importer_gramps(Path(args.gramps), Path(args.db), label=args.label, ajouter=args.ajouter)
    except GrampsImportError as exc:
        print(f"Erreur : {exc}", file=sys.stderr)
        return 2
    print(f"Import Gramps OK : {n_p} personnes, {n_e} événements, {n_r} relations.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
