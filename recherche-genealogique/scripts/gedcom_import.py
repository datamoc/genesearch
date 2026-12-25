#!/usr/bin/env python3
"""Import a GEDCOM file (Geneanet, Heredis, ... export) into the investigation database.

Usage: python gedcom_import.py tree.ged investigation.db [--label "..."]. Run without arguments for the
help in the chosen language. Every imported fact is level B (a tree, not a record seen).
"""
import re
import sqlite3
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import i18n  # noqa: E402
from i18n import tr  # noqa: E402
from gedcom_relation_evidence import (  # noqa: E402
    citation_text,
    parent_citation_node,
    relation_claim,
    union_citation_node,
)

EVENT_KINDS = {
    "BIRT": "naissance", "CHR": "baptême", "BAPM": "baptême", "DEAT": "décès", "BURI": "inhumation",
    "MARR": "mariage", "DIV": "divorce", "OCCU": "profession", "RESI": "résidence",
    "EMIG": "émigration", "IMMI": "immigration", "CENS": "recensement",
}


def read_text(path: Path) -> str:
    raw = path.read_bytes()
    for enc in ("utf-8-sig", "cp1252", "latin-1"):
        try:
            return raw.decode(enc)
        except UnicodeDecodeError:
            continue
    return raw.decode("latin-1", errors="replace")


def parse_records(text: str):
    """Retourne la liste des enregistrements de niveau 0 sous forme de nœuds (level, tag, value, children)."""
    root = {"level": -1, "tag": "ROOT", "value": "", "xref": None, "children": []}
    stack = [root]
    line_re = re.compile(r"^\s*(\d+)\s+(@[^@]+@\s+)?(\w+)\s?(.*)$")
    for line in text.splitlines():
        m = line_re.match(line)
        if not m:
            continue
        level, xref, tag, value = int(m[1]), (m[2] or "").strip() or None, m[3], m[4]
        if tag in ("CONC", "CONT") and stack[-1]["level"] < level:
            sep = "" if tag == "CONC" else "\n"
            stack[-1]["value"] += sep + value
            continue
        node = {"level": level, "tag": tag, "value": value, "xref": xref, "children": []}
        while stack[-1]["level"] >= level:
            stack.pop()
        stack[-1]["children"].append(node)
        stack.append(node)
    return root["children"]


def child(node, tag):
    return next((c for c in node["children"] if c["tag"] == tag), None)


def event_row(node):
    date, place = child(node, "DATE"), child(node, "PLAC")
    return (date["value"] if date else None, place["value"] if place else None, node["value"] or None)


def main() -> int:
    args = i18n.init(sys.argv[1:])
    label = "Import GEDCOM"
    if "--label" in args:
        i = args.index("--label")
        label = args[i + 1]
        del args[i:i + 2]
    if len(args) != 2:
        print(tr("imp.help"), file=sys.stderr)
        return 2
    ged_path, db_path = Path(args[0]), Path(args[1])
    records = parse_records(read_text(ged_path))

    conn = sqlite3.connect(db_path)
    conn.execute("PRAGMA foreign_keys = ON")
    cur = conn.cursor()
    cur.execute("INSERT INTO sources(label, local_file, consulted) VALUES (?, ?, date('now'))",
                (f"{label} ({ged_path.name})", str(ged_path)))
    source_id = cur.lastrowid

    cited = {}

    def cited_source(node):
        """Source citée par l'arbre pour ce fait (une ligne par citation distincte), sinon l'import lui-même."""
        text = citation_text(node)   # vide aussi quand node vaut None
        if not text:
            return source_id
        if text not in cited:
            url = re.search(r"https?://[^\s)]+", text)
            cur.execute("INSERT INTO sources(label, url, reference, local_file) VALUES (?,?,?,?)",
                        (text, url[0] if url else None, f"citée par : {label}", str(ged_path)))
            cited[text] = cur.lastrowid
        return cited[text]

    def add_evidence(claim, event_id, src, relation_id=None):
        cur.execute("""INSERT INTO evidence(
                           claim, event_id, relation_id, source_id, certainty, reader)
                       VALUES (?,?,?,?,'B','import')""",
                    (claim.strip(), event_id, relation_id, src))

    names = {}
    person_ids = {}
    racine_xref = None  # xref de la personne marquée _ROOT (tag custom de gedcom_export.py)
    n_events = n_rel = 0

    for rec in (r for r in records if r["tag"] == "INDI"):
        name_node = child(rec, "NAME")
        raw = name_node["value"] if name_node else ""
        m = re.match(r"^(.*?)\s*/([^/]*)/\s*(.*)$", raw)
        given, surname = (m[1].strip(), m[2].strip()) if m else (raw.strip(), "")
        full = " ".join(p for p in (given, surname.upper() if surname else "") if p) or "(sans nom)"
        sex = child(rec, "SEX")
        note = child(rec, "NOTE")
        cur.execute(
            "INSERT INTO persons(gedcom_id, full_name, given_names, surname, sex, notes) VALUES (?,?,?,?,?,?)",
            (rec["xref"], full, given, surname, sex["value"] if sex else None, note["value"] if note else None))
        pid = person_ids[rec["xref"]] = cur.lastrowid
        names[pid] = full
        if racine_xref is None and child(rec, "_ROOT") is not None:
            racine_xref = rec["xref"]
        if cited_source(rec) != source_id:
            add_evidence(f"{full} : fiche", None, cited_source(rec))
        for ev in rec["children"]:
            kind = EVENT_KINDS.get(ev["tag"])
            if kind:
                date, place, details = event_row(ev)
                cur.execute("INSERT INTO events(person_id, kind, date, place, details) VALUES (?,?,?,?,?)",
                            (pid, kind, date, place, details))
                add_evidence(f"{full} : {kind} {date or ''} {place or ''}", cur.lastrowid, cited_source(ev))
                n_events += 1

    if racine_xref and racine_xref in person_ids:
        # Aller-retour du tag custom _ROOT : restaure la personne racine (sosa 1).
        racine_pid = person_ids[racine_xref]
        cur.execute("CREATE TABLE IF NOT EXISTS parametres "
                    "(cle TEXT PRIMARY KEY, valeur TEXT NOT NULL)")
        cur.execute("INSERT OR REPLACE INTO parametres (cle, valeur) "
                    "VALUES ('racine_person_id', ?)", (str(racine_pid),))
        print(tr("imp.root", name=names[racine_pid], pid=racine_pid))

    for fam in (r for r in records if r["tag"] == "FAM"):
        husb, wife = child(fam, "HUSB"), child(fam, "WIFE")
        h = person_ids.get(husb["value"]) if husb else None
        w = person_ids.get(wife["value"]) if wife else None
        marr = child(fam, "MARR")
        if h and w:
            cur.execute("INSERT INTO relations(person_a, person_b, kind) VALUES (?,?,'époux')", (h, w))
            relation_id = cur.lastrowid
            citation_node = union_citation_node(fam, marr)
            add_evidence(relation_claim("époux", names[h], names[w]), None,
                         cited_source(citation_node), relation_id=relation_id)
            n_rel += 1
        if marr:
            date, place, details = event_row(marr)
            for spouse in (h, w):
                if spouse:
                    cur.execute("INSERT INTO events(person_id, kind, date, place, details) VALUES (?,?,?,?,?)",
                                (spouse, "mariage", date, place, details))
                    add_evidence(f"{names[spouse]} : mariage {date or ''} {place or ''}", cur.lastrowid,
                                 cited_source(marr))
                    n_events += 1
        for chil in (c for c in fam["children"] if c["tag"] == "CHIL"):
            cid = person_ids.get(chil["value"])
            for parent in (h, w):
                if parent and cid:
                    cur.execute("INSERT INTO relations(person_a, person_b, kind) VALUES (?,?,'parent')", (parent, cid))
                    relation_id = cur.lastrowid
                    citation_node = parent_citation_node(fam, chil)
                    add_evidence(relation_claim("parent", names[parent], names[cid]), None,
                                 cited_source(citation_node), relation_id=relation_id)
                    n_rel += 1

    conn.commit()
    conn.close()
    print(tr("imp.done", persons=len(person_ids), events=n_events, rels=n_rel, file=ged_path.name, source=source_id))
    return 0


if __name__ == "__main__":
    sys.exit(main())
