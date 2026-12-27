#!/usr/bin/env python3
"""Exporte la base d'enquête au format Gramps XML (.gramps compressé gzip ou .xml).

Usage : python gramps_export.py <base.db> <sortie.gramps|sortie.xml> [--complet] [--vivants]

Les personnes probablement vivantes sont masquées par défaut (nom, dates, lieux, liens et
notes les nommant) ; --vivants désactive le masquage, pour un fichier local uniquement.
"""
import argparse
import gzip
import os
import sqlite3
import sys
import xml.etree.ElementTree as ET
from datetime import datetime, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from gedcom_masque import FuiteDetectee, Masque  # noqa: E402
from gedcom_texte import build_families, clean, mariages_par_famille  # noqa: E402
from i18n import tr  # noqa: E402

NS = "http://gramps-project.org/xml/1.7.1/"
EVENT_TYPES = {
    "naissance": "Birth",
    "baptême": "Baptism",
    "décès": "Death",
    "inhumation": "Burial",
    "mariage": "Marriage",
    "divorce": "Divorce",
    "profession": "Occupation",
    "résidence": "Residence",
    "émigration": "Emigration",
    "immigration": "Immigration",
    "recensement": "Census",
}
CONFIDENCE = {"A": "3", "B": "2", "C": "1"}


def _chemin_base(conn) -> str:
    return next(r[2] for r in conn.execute("PRAGMA database_list") if r[1] == "main")


def _controler_xml(xml_bytes: bytes, masque: Masque) -> None:
    if not masque.motif:
        return
    root = ET.fromstring(xml_bytes)
    fuites = []
    for elem in root.iter():
        tag = elem.tag.split("}")[-1]
        if tag in ("first", "surname", "call"):
            continue
        if elem.text and masque.nomme_un_vivant(elem.text):
            fuites.append(tag)
        for k, v in elem.attrib.items():
            if v and masque.nomme_un_vivant(v):
                fuites.append(f"{tag}@{k}")
    if fuites:
        raise FuiteDetectee(tr("exp.leak", n=len(fuites), where=", ".join(sorted(set(fuites)))))


def _ajouter_date(parent, raw_date: str) -> None:
    if not raw_date:
        return
    d = raw_date.strip()
    if d.upper().startswith(("ABT ", "EST ", "CAL ")):
        ET.SubElement(parent, "dateval", {"val": d[4:].strip(), "quality": "estimated"})
    elif d.upper().startswith("BEF "):
        ET.SubElement(parent, "dateval", {"val": d[4:].strip(), "type": "before"})
    elif d.upper().startswith("AFT "):
        ET.SubElement(parent, "dateval", {"val": d[4:].strip(), "type": "after"})
    elif len(d) >= 4 and d[:4].isdigit() and all(c in "0123456789-" for c in d):
        ET.SubElement(parent, "dateval", {"val": d})
    else:
        ET.SubElement(parent, "datestr", {"val": d})


def exporter_gramps(conn, out_path: Path, complet: bool = False, mask: bool = True) -> tuple:
    masque = Masque(_chemin_base(conn), mask)
    persons = {r["id"]: dict(r) for r in conn.execute("SELECT * FROM persons ORDER BY id")}
    evenements = {}
    for r in conn.execute("SELECT * FROM events ORDER BY id"):
        evenements.setdefault(r["person_id"], []).append(dict(r))
    fams = build_families(conn)
    mariages, mariages_restants = mariages_par_famille(fams, evenements)

    sources = {}
    preuves_event = {}
    if complet:
        sources = {r["id"]: dict(r) for r in conn.execute("SELECT * FROM sources ORDER BY id")}
        for row in map(dict, conn.execute("SELECT * FROM evidence WHERE event_id IS NOT NULL ORDER BY id")):
            preuves_event.setdefault(row["event_id"], []).append(row)

    root = ET.Element("database", {"xmlns": NS})
    header = ET.SubElement(root, "header")
    ET.SubElement(
        header,
        "created",
        {"date": datetime.now(timezone.utc).strftime("%Y-%m-%d"), "version": "5.1.0"},
    )
    researcher = ET.SubElement(header, "researcher")
    ET.SubElement(researcher, "resname").text = "recherche-genealogique"

    events_el = ET.SubElement(root, "events")
    people_el = ET.SubElement(root, "people")
    families_el = ET.SubElement(root, "families")
    citations_el = ET.SubElement(root, "citations") if complet else None
    sources_el = ET.SubElement(root, "sources") if complet else None
    places_el = ET.SubElement(root, "places")

    place_handles = {}

    def get_place_handle(name: str):
        name = masque.texte(clean(name))
        if not name:
            return None
        if name not in place_handles:
            h = f"_p_{len(place_handles) + 1}"
            place_handles[name] = h
            p_el = ET.SubElement(places_el, "placeobj", {"handle": h, "id": f"P{len(place_handles):04d}", "type": "Unknown"})
            ET.SubElement(p_el, "ptitle").text = name
        return place_handles[name]

    cit_counter = 0

    def add_citations(ev_el, event_id: int) -> None:
        nonlocal cit_counter
        if not complet:
            return
        for pr in preuves_event.get(event_id, []):
            cit_counter += 1
            ch = f"_c_{cit_counter}"
            c_el = ET.SubElement(citations_el, "citation", {"handle": ch, "id": f"C{cit_counter:04d}"})
            cert = (pr["certainty"] or "B").strip().upper()
            ET.SubElement(c_el, "confidence").text = CONFIDENCE.get(cert, "2")
            page_txt = " ".join(x for x in (pr["claim"], pr["notes"] or "") if x).strip()
            if page_txt:
                ET.SubElement(c_el, "page").text = masque.texte(page_txt)
            if pr["source_id"] and pr["source_id"] in sources:
                ET.SubElement(c_el, "sourceref", {"hlink": f"_s_{pr['source_id']}"})
            ET.SubElement(ev_el, "citationref", {"hlink": ch})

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

    ev_handles_by_person = {}
    for pid, p in persons.items():
        if pid in masque.vivants:
            continue
        for e in evenements.get(pid, []):
            if e["kind"] == "mariage" and e["id"] not in mariages_restants:
                continue
            eh = f"_e_{e['id']}"
            ev_el = ET.SubElement(events_el, "event", {"handle": eh, "id": f"E{e['id']:04d}"})
            ET.SubElement(ev_el, "type").text = EVENT_TYPES.get(e["kind"], e["kind"])
            if e["date"]:
                _ajouter_date(ev_el, masque.texte(clean(e["date"])))
            ph = get_place_handle(e["place"]) if e["place"] else None
            if ph:
                ET.SubElement(ev_el, "place", {"hlink": ph})
            if e["details"]:
                ET.SubElement(ev_el, "description").text = masque.texte(clean(e["details"]))
            add_citations(ev_el, e["id"])
            ev_handles_by_person.setdefault(pid, []).append(eh)

    for pid, p in persons.items():
        ph = f"_i_{pid}"
        p_el = ET.SubElement(people_el, "person", {"handle": ph, "id": f"I{pid:04d}"})
        if pid in masque.vivants:
            ET.SubElement(p_el, "gender").text = "U"
            name_el = ET.SubElement(p_el, "name", {"type": "Unknown"})
            ET.SubElement(name_el, "first").text = tr("exp.masked.name")
            continue
        sex = (p["sex"] or "U").upper()
        ET.SubElement(p_el, "gender").text = sex if sex in ("M", "F", "U") else "U"
        name_el = ET.SubElement(p_el, "name", {"type": "Birth Name"})
        given = clean(p["given_names"]) or (clean(p["full_name"]) if not clean(p["surname"]) else "")
        surname = clean(p["surname"])
        if given:
            ET.SubElement(name_el, "first").text = given
        if surname:
            ET.SubElement(name_el, "surname").text = surname
        for eh in ev_handles_by_person.get(pid, []):
            ET.SubElement(p_el, "eventref", {"hlink": eh, "role": "Primary"})
        for fi in famc_of.get(pid, []):
            ET.SubElement(p_el, "childof", {"hlink": f"_f_{fi}"})
        for fi in fams_of.get(pid, []):
            ET.SubElement(p_el, "parentin", {"hlink": f"_f_{fi}"})

    for i, (membres, enfants) in valides.items():
        f_el = ET.SubElement(families_el, "family", {"handle": f"_f_{i}", "id": f"F{i:04d}"})
        ET.SubElement(f_el, "rel", {"type": "Married" if len(membres) == 2 else "Unknown"})
        for idx, m in enumerate(membres):
            sex = (persons[m]["sex"] or "").upper()
            if sex == "F":
                tag = "mother"
            elif sex == "M":
                tag = "father"
            else:
                tag = "father" if idx == 0 else "mother"
            ET.SubElement(f_el, tag, {"hlink": f"_i_{m}"})
        if len(membres) == 2:
            for groupe in mariages.get(i, []):
                e = groupe[0]
                eh = f"_em_{e['id']}"
                ev_el = ET.SubElement(events_el, "event", {"handle": eh, "id": f"EM{e['id']:04d}"})
                ET.SubElement(ev_el, "type").text = "Marriage"
                if e["date"]:
                    _ajouter_date(ev_el, masque.texte(clean(e["date"])))
                ph = get_place_handle(e["place"]) if e["place"] else None
                if ph:
                    ET.SubElement(ev_el, "place", {"hlink": ph})
                add_citations(ev_el, e["id"])
                ET.SubElement(f_el, "eventref", {"hlink": eh, "role": "Family"})
        for c in enfants:
            ET.SubElement(f_el, "childref", {"hlink": f"_i_{c}"})

    if complet:
        for sid, s in sources.items():
            s_el = ET.SubElement(sources_el, "source", {"handle": f"_s_{sid}", "id": f"S{sid:04d}"})
            ET.SubElement(s_el, "stitle").text = masque.texte(s["label"])
            if s["reference"]:
                ET.SubElement(s_el, "sabbrev").text = masque.texte(s["reference"])

    ET.indent(root, space="  ")
    xml_bytes = b'<?xml version="1.0" encoding="UTF-8"?>\n' + ET.tostring(root, encoding="utf-8") + b"\n"
    _controler_xml(xml_bytes, masque)

    out_path = Path(out_path)
    tmp = out_path.with_name(out_path.name + ".provisoire")
    try:
        if out_path.suffix.lower() == ".xml":
            tmp.write_bytes(xml_bytes)
        else:
            with gzip.open(tmp, "wb") as gz:
                gz.write(xml_bytes)
        os.replace(tmp, out_path)
    finally:
        tmp.unlink(missing_ok=True)
    return len(persons), len(valides)


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description="Exporte une base SQLite vers Gramps XML (.gramps ou .xml).")
    parser.add_argument("db", help="Base SQLite")
    parser.add_argument("out", help="Fichier de sortie (.gramps ou .xml)")
    parser.add_argument("--complet", action="store_true", help="Inclure sources et citations")
    parser.add_argument("--vivants", action="store_true", help="Ne pas masquer les personnes probablement vivantes")
    args = parser.parse_args(argv)

    db_path = Path(args.db)
    if not db_path.exists():
        print(f"Base introuvable : {db_path}", file=sys.stderr)
        return 1
    conn = sqlite3.connect(str(db_path))
    conn.row_factory = sqlite3.Row
    try:
        n_p, n_f = exporter_gramps(conn, Path(args.out), complet=args.complet, mask=not args.vivants)
    finally:
        conn.close()
    print(f"Export Gramps XML écrit : {args.out} ({n_p} personnes, {n_f} familles).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
