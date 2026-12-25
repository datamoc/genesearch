#!/usr/bin/env python3
"""Import a GEDCOM file (Geneanet, Heredis, ... export) into the investigation database.

Usage: python gedcom_import.py tree.ged investigation.db [--label "..."] [--restaurer] [--ajouter]
Run without arguments for the help in the chosen language.

Every imported fact is level B (a tree, not a record seen), whatever QUAY the file claims.
--restaurer reads back a file written by `gedcom_export.py --complet` and restores its levels.
Nothing is dropped silently: tags that are not imported are counted and listed.
"""
import re
import sqlite3
import sys
from collections import Counter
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
POINTEUR = re.compile(r"@[^@\s]+@")
NIVEAUX = {"3": "A", "2": "B", "1": "C"}
PRIS_EN_CHARGE = {
    "INDI": {"NAME", "SEX", "NOTE", "SOUR", "FAMS", "FAMC", "_ROOT", "EVEN"} | set(EVENT_KINDS),
    "FAM": {"HUSB", "WIFE", "CHIL", "MARR", "SOUR", "_COPARENTS"},
    "SOUR": {"TITL", "ABBR", "NOTE", "OBJE", "_URL", "_CONSULTED"},
}


class ImportImpossible(Exception):
    """The file cannot be imported; nothing has been written."""


def read_text(path: Path) -> str:
    raw = path.read_bytes()
    encodings = ("utf-16",) if raw[:2] in (b"\xff\xfe", b"\xfe\xff") else ("utf-8-sig", "cp1252", "latin-1")
    for enc in encodings:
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
    for line in re.split(r"\r\n|\r|\n", text):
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


def values(node, tag):
    return [c["value"] for c in node["children"] if c["tag"] == tag and c["value"]]


def first(node, tag):
    return next(iter(values(node, tag)), None)


def event_row(node):
    date, place = child(node, "DATE"), child(node, "PLAC")
    return (date["value"] if date else None, place["value"] if place else None, node["value"] or None)


def details_of(node):
    """Valeur de l'événement puis ses notes ; « Y » veut seulement dire que l'événement a eu lieu."""
    valeur = [] if node["value"].strip() in ("", "Y") else [node["value"]]
    return "\n".join(valeur + values(node, "NOTE")) or None


def est_un_export_maison(records) -> bool:
    entete = next((r for r in records if r["tag"] == "HEAD"), None)
    return bool(entete) and first(entete, "SOUR") == "recherche-genealogique"


def verifier(records):
    """Refuse avant toute écriture ce qui donnerait une base fausse."""
    if not any(r["tag"] == "INDI" for r in records):
        raise ImportImpossible(tr("imp.empty"))
    doubles = [x for x, n in Counter(r["xref"] for r in records if r["xref"]).items() if n > 1]
    if doubles:
        raise ImportImpossible(tr("imp.duplicate", n=len(doubles), ids=", ".join(sorted(doubles)[:5])))


class Importeur:
    def __init__(self, conn, records, ged_path: Path, label: str, restaurer: bool):
        self.cur, self.records, self.ged_path = conn.cursor(), records, ged_path
        self.label, self.restaurer = label, restaurer
        self.fiches = {r["xref"]: r for r in records if r["tag"] == "SOUR" and r["xref"]}
        self.sources, self.cited = {}, {}
        self.names, self.person_ids = {}, {}
        self.n_events = self.n_rel = 0
        self.source_id = self.ajouter_source(f"{label} ({ged_path.name})", fichier=str(ged_path))
        self.cur.execute("UPDATE sources SET consulted = date('now') WHERE id = ?", (self.source_id,))

    # --- sources et preuves ---
    def ajouter_source(self, libelle, url=None, reference=None, fichier=None, consulte=None):
        self.cur.execute("INSERT INTO sources(label, url, reference, local_file, consulted) VALUES (?,?,?,?,?)",
                         (libelle, url, reference, fichier, consulte))
        return self.cur.lastrowid

    def source_declaree(self, xref):
        """La source décrite par l'enregistrement SOUR du fichier, créée une seule fois."""
        if xref not in self.fiches:
            return None
        if xref not in self.sources:
            fiche = self.fiches[xref]
            url = first(fiche, "_URL") or next(
                (m[0] for t in values(fiche, "NOTE") if (m := re.search(r"https?://[^\s)]+", t))), None)
            fichiers = [f for o in fiche["children"] if o["tag"] == "OBJE" for f in values(o, "FILE")]
            reference = first(fiche, "ABBR")
            self.sources[xref] = self.ajouter_source(
                first(fiche, "TITL") or reference or xref, url, reference, "; ".join(fichiers) or None,
                first(fiche, "_CONSULTED"))
        return self.sources[xref]

    def source_en_texte(self, node):
        """Source citée en toutes lettres (une ligne par citation distincte), ou None."""
        textes = [c for c in (node or {"children": []})["children"]
                  if c["tag"] == "SOUR" and not POINTEUR.fullmatch(c["value"].strip())]
        text = citation_text({"children": textes})
        if not text:
            return None
        if text not in self.cited:
            url = re.search(r"https?://[^\s)]+", text)
            self.cited[text] = self.ajouter_source(
                text, url[0] if url else None, f"citée par : {self.label}", str(self.ged_path))
        return self.cited[text]

    def add_evidence(self, claim, event_id, src, relation_id=None, certainty="B", reader="import", notes=None):
        self.cur.execute("""INSERT INTO evidence(claim, event_id, relation_id, source_id, certainty, reader, notes)
                            VALUES (?,?,?,?,?,?,?)""",
                         (claim.strip(), event_id, relation_id, src, certainty, reader, notes))

    def restaurer_preuve(self, citation, event_id=None, relation_id=None):
        """Remet une preuve telle que notre export l'a écrite."""
        niveau = first(citation, "_CERT") or NIVEAUX.get((first(citation, "QUAY") or "").strip(), "B")
        source = self.source_declaree(citation["value"].strip())
        self.add_evidence(first(citation, "_CLAIM") or first(citation, "NOTE") or "", event_id, source,
                          relation_id, niveau, first(citation, "_READER"), first(citation, "_NOTES"))

    def preuves(self, claim, node, event_id=None, relation_id=None, sinon_import=True):
        """Preuves de niveau B d'un arbre tiers : une par source déclarée, plus la citation en texte."""
        trouvees = False
        for c in (node or {"children": []})["children"]:
            source = self.source_declaree(c["value"].strip()) if c["tag"] == "SOUR" else None
            if source:
                notes = [f"{tr('imp.page')} {first(c, 'PAGE')}"] if first(c, "PAGE") else []
                notes += [tr("imp.quay", quay=first(c, "QUAY"))] if first(c, "QUAY") else []
                self.add_evidence(claim, event_id, source, relation_id,
                                  notes="\n".join(notes + values(c, "NOTE")) or None)
                trouvees = True
        texte = self.source_en_texte(node)
        if texte or (sinon_import and not trouvees):
            self.add_evidence(claim, event_id, texte or self.source_id, relation_id)

    # --- personnes ---
    def evenement(self, pid, node, kind, details, citations=None):
        date, place, _ = event_row(node)
        self.cur.execute("INSERT INTO events(person_id, kind, date, place, details) VALUES (?,?,?,?,?)",
                         (pid, kind, date, place, details))
        event_id = self.cur.lastrowid
        self.n_events += 1
        if self.restaurer:
            for c in citations if citations is not None else [c for c in node["children"] if c["tag"] == "SOUR"]:
                self.restaurer_preuve(c, event_id=event_id)
        else:
            self.preuves(f"{self.names[pid]} : {kind} {date or ''} {place or ''}", node, event_id=event_id)

    def personne(self, rec):
        name_node = child(rec, "NAME")
        raw = name_node["value"] if name_node else ""
        m = re.match(r"^(.*?)\s*/([^/]*)/\s*(.*)$", raw, re.S)
        given, surname = (m[1].strip(), m[2].strip()) if m else (raw.strip(), "")
        full = " ".join(p for p in (given, surname.upper() if surname else "") if p) or "(sans nom)"
        naissance = None
        notes = values(rec, "NOTE")
        autres = [n["value"].replace("/", "").strip() for n in rec["children"] if n["tag"] == "NAME"][1:]
        if self.restaurer:
            full = first(name_node, "_FULL") or full if name_node else full
            naissance = first(name_node, "NICK") if name_node else None
        elif autres:
            notes.append(tr("imp.names", names=" ; ".join(autres)))
        self.cur.execute("INSERT INTO persons(gedcom_id, full_name, given_names, surname, birth_name, sex, notes) "
                         "VALUES (?,?,?,?,?,?,?)",
                         (rec["xref"], full, given, surname, naissance, first(rec, "SEX"), "\n".join(notes) or None))
        pid = self.person_ids[rec["xref"]] = self.cur.lastrowid
        self.names[pid] = full
        if not self.restaurer:
            self.preuves(f"{full} : fiche", rec, sinon_import=False)
        for ev in rec["children"]:
            kind = EVENT_KINDS.get(ev["tag"])
            details = details_of(ev)
            if ev["tag"] == "EVEN":
                kind = first(ev, "TYPE") or tr("imp.event")
            if kind:
                self.evenement(pid, ev, kind, details)

    def racine(self):
        """Aller-retour du tag custom _ROOT : restaure la personne racine (sosa 1)."""
        xref = next((r["xref"] for r in self.records if r["tag"] == "INDI" and child(r, "_ROOT")), None)
        if xref not in self.person_ids:
            return
        pid = self.person_ids[xref]
        self.cur.execute("CREATE TABLE IF NOT EXISTS parametres (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL)")
        self.cur.execute("INSERT OR REPLACE INTO parametres (cle, valeur) VALUES ('racine_person_id', ?)",
                         (str(pid),))
        print(tr("imp.root", name=self.names[pid], pid=pid))

    # --- familles ---
    def relation(self, kind, a, b, fam, citation_node):
        self.cur.execute("INSERT INTO relations(person_a, person_b, kind) VALUES (?,?,?)", (a, b, kind))
        relation_id = self.cur.lastrowid
        self.n_rel += 1
        if not self.restaurer:
            self.preuves(relation_claim(kind, self.names[a], self.names[b]), citation_node, relation_id=relation_id)
            return
        paires = [(a, b)] + ([(b, a)] if kind == "époux" else [])
        for c in (c for c in fam["children"] if c["tag"] == "SOUR"):
            _, _, lien = (first(c, "_REL") or "").partition(" ")
            if tuple(self.person_ids.get(x) for x in lien.split()) in paires \
                    and (first(c, "_REL").startswith("parent ")) == (kind == "parent"):
                self.restaurer_preuve(c, relation_id=relation_id)

    def mariage(self, marr, epoux):
        if not self.restaurer:
            for pid in epoux:
                self.evenement(pid, marr, "mariage", details_of(marr))
            return
        for pour in (c for c in marr["children"] if c["tag"] == "_FOR"):
            pid = self.person_ids.get(pour["value"].strip())
            if pid:
                citations = [c for c in marr["children"]
                             if c["tag"] == "SOUR" and first(c, "_FOR") == pour["value"]]
                self.evenement(pid, marr, "mariage", first(pour, "NOTE"), citations)

    def famille(self, fam):
        parents = [self.person_ids.get(c["value"]) for c in fam["children"] if c["tag"] in ("HUSB", "WIFE")]
        parents = [p for p in parents if p]
        mariages = [c for c in fam["children"] if c["tag"] == "MARR"]
        if len(parents) == 2 and not (self.restaurer and child(fam, "_COPARENTS")):
            self.relation("époux", *parents, fam, union_citation_node(fam, mariages[0] if mariages else None))
        for marr in mariages:
            self.mariage(marr, parents)
        for chil in (c for c in fam["children"] if c["tag"] == "CHIL"):
            cid = self.person_ids.get(chil["value"])
            for parent in parents if cid else []:
                self.relation("parent", parent, cid, fam, parent_citation_node(fam, chil))

    def importer(self) -> Counter:
        for rec in (r for r in self.records if r["tag"] == "INDI"):
            self.personne(rec)
        self.racine()
        for fam in (r for r in self.records if r["tag"] == "FAM"):
            self.famille(fam)
        if self.restaurer:
            for xref in self.fiches:
                self.source_declaree(xref)  # même celles qu'aucune preuve ne cite
            for rec in (r for r in self.records if r["tag"] == "_EVID"):
                for c in (c for c in rec["children"] if c["tag"] == "SOUR"):
                    self.restaurer_preuve(c)
        return self.non_repris()

    def non_repris(self) -> Counter:
        restes = Counter()
        for r in self.records:
            if r["tag"] in PRIS_EN_CHARGE:
                for c in r["children"]:
                    if c["tag"] not in PRIS_EN_CHARGE[r["tag"]]:
                        restes[f"{r['tag']}.{c['tag']}"] += 1
            elif r["tag"] not in ("HEAD", "TRLR", "SUBM") and not (r["tag"] == "_EVID" and self.restaurer):
                restes[r["tag"]] += 1
        return restes


def main() -> int:
    args = i18n.init(sys.argv[1:])
    label = "Import GEDCOM"
    if "--label" in args:
        i = args.index("--label")
        if i + 1 >= len(args):
            print(tr("imp.help"), file=sys.stderr)
            return 2
        label = args[i + 1]
        del args[i:i + 2]
    options = {a for a in args if a.startswith("--")}
    fichiers = [a for a in args if not a.startswith("--")]
    if len(fichiers) != 2 or options - {"--restaurer", "--ajouter"}:
        print(tr("imp.help"), file=sys.stderr)
        return 2
    ged_path, db_path = Path(fichiers[0]), Path(fichiers[1])
    if not db_path.is_file():
        print(tr("exp.nodb", db=db_path), file=sys.stderr)
        return 2
    records = parse_records(read_text(ged_path))
    conn = sqlite3.connect(db_path)
    try:
        verifier(records)
        maison = est_un_export_maison(records)
        if "--restaurer" in options and not maison:
            raise ImportImpossible(tr("imp.notours"))
        deja = conn.execute("SELECT COUNT(*) FROM persons").fetchone()[0]
        if deja and "--ajouter" not in options:
            raise ImportImpossible(tr("imp.notempty", n=deja))
        conn.execute("PRAGMA foreign_keys = ON")
        importeur = Importeur(conn, records, ged_path, label, "--restaurer" in options)
        restes = importeur.importer()
        conn.commit()
    except ImportImpossible as erreur:
        print(erreur, file=sys.stderr)
        return 1
    finally:
        conn.close()  # sans commit, SQLite annule tout
    niveau = tr("imp.restored") if "--restaurer" in options else "B"
    print(tr("imp.done", persons=len(importeur.person_ids), events=importeur.n_events, rels=importeur.n_rel,
             file=ged_path.name, source=importeur.source_id, level=niveau))
    if restes:
        print(tr("imp.skipped", list=", ".join(f"{tag} ({n})" for tag, n in sorted(restes.items()))))
    if maison and "--restaurer" not in options:
        print(tr("imp.ours"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
