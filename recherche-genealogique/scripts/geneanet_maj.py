#!/usr/bin/env python3
"""Build a GeneWeb file (.gw) that updates the Geneanet tree with the facts of the investigation database.

Usage: python geneanet_maj.py investigation.db tree.gw updated.gw [--ged tree.ged] [--rapport report.json]

tree.gw and tree.ged are the two exports of the same day; the database was created from tree.ged. The tool reads
them, applies only what changed in the database, writes a new file, then reads it back and compares it with the
database. The downloaded files and the database are never modified. Everything unchanged (privacy flags, homonym
numbers, notes, pictures) is copied as is; a GEDCOM file would lose the privacy flags. Standard library only.
"""
import json
import re
import sqlite3
import sys
import unicodedata
from collections import Counter, defaultdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import gedcom_import as ged  # noqa: E402
import i18n  # noqa: E402
from i18n import tr  # noqa: E402

MONTHS = {m: i for i, m in enumerate("JAN FEB MAR APR MAY JUN JUL AUG SEP OCT NOV DEC".split(), 1)}
PREFIXES = {"ABT": "~", "EST": "~", "CAL": "~", "BEF": "<", "AFT": ">"}
FIELDS = ("occu", "src", "bp", "bn", "bs", "pp", "pn", "ps", "dp", "dn", "ds", "rp", "rn", "rs")
# kind in the database -> (event tag, position of the date, place label, source label) on the person line
PERSON_EVENTS = {"naissance": ("#birt", "birth", "bp", "bs"), "baptême": ("#bapt", "bapt", "pp", "ps"),
                 "décès": ("#deat", "death", "dp", "ds"), "inhumation": ("#buri", "buri", "rp", "rs")}
OTHER_EVENTS = {"recensement": "#cens", "résidence": "#resi", "émigration": "#emig", "immigration": "#immi"}
PUBLIC_BEFORE = 1900
MAX_SOURCES = 3


class FormatError(ValueError):
    """The .gw file contains something this tool does not know: better to stop than to lose data."""


# ---------- text of the .gw format ----------

def decode(token):
    return re.sub(r"\\(.)|_", lambda m: m[1] if m[1] else " ", token).strip()


def encode(text, name=False):
    """Same rules as GeneWeb's own exporter (gen_correct_string)."""
    text = " ".join(str(text or "").split())
    if not text:
        return "_"
    text = text.replace("\\", "\\\\").replace("_", "\\_").replace(" ", "_")
    first = text[0]
    plain = first.isascii() and (first.isalpha() or (first.isdigit() and not name))
    return text if plain or not first.isascii() else "_" + text


def name_key(text):
    """Key used by GeneWeb to recognise a name: no accents, no case, no punctuation."""
    text = unicodedata.normalize("NFD", text.lower().replace("œ", "oe").replace("æ", "ae").replace("ß", "ss"))
    return " ".join(re.sub(r"[^a-z0-9]+", " ", "".join(c for c in text if not unicodedata.combining(c))).split())


def _one_date(text):
    parts = text.split()
    if not parts or not re.fullmatch(r"\d{1,4}", parts[-1]) or len(parts) > 3:
        return None
    numbers = [str(int(parts[-1]))]
    if len(parts) > 1:
        if parts[-2] not in MONTHS:
            return None
        numbers.insert(0, str(MONTHS[parts[-2]]))
    if len(parts) == 3:
        if not parts[0].isdigit() or not 1 <= int(parts[0]) <= 31:
            return None
        numbers.insert(0, str(int(parts[0])))
    return "/".join(numbers)


def gw_date(text):
    """GEDCOM date -> GeneWeb date; '' if there is no date, None if it cannot be converted."""
    text = " ".join((text or "").upper().split())
    if not text:
        return ""
    period = re.fullmatch(r"(?:BET (.+) AND|FROM (.+) TO) (.+)", text)
    if period:
        a, b = _one_date(period[1] or period[2]), _one_date(period[3])
        return f"{a}..{b}" if a and b else None
    word, _, rest = text.partition(" ")
    if word in PREFIXES:
        date = _one_date(rest)
        return PREFIXES[word] + date if date else None
    return _one_date(text)


def is_date(token):
    return bool(re.match(r"[~?<>]?-?\d", token)) or token.startswith("0(")


# ---------- reading ----------

class Person:
    def __init__(self, surname, given, occ):
        self.surname, self.given, self.occ = surname, given, occ
        self.sex = None
        self.head, self.access, self.info = [], "", {}   # person line
        self.events, self.has_block = [], False           # pevt block
        self.db_id = self.ged_id = None
        self.defined = False

    @property
    def key(self):
        return self.surname, self.given, self.occ

    def ref(self):
        return f"{self.surname} {self.given}" + (f".{self.occ}" if self.occ else "")

    def label(self):
        return f"{decode(self.given)} {decode(self.surname)}".strip()


class Family:
    def __init__(self):
        self.members, self.bogus = [None, None], ["? ?", "? ?"]
        self.defines = [False, False]
        self.wedding = ["+"]        # tokens between the two spouses
        self.lines = []             # src, csrc, cbp, comm, wit
        self.events, self.has_events = [], False
        self.children, self.has_children = [], False

    def couple(self):
        return frozenset(id(p) for p in self.members if p)


def split_name(token):
    m = re.fullmatch(r"(.+?)\.(\d+)", token)
    return (m[1], int(m[2])) if m else (token, 0)


def read_info(person, tokens):
    """Parses what follows a name on a person line, in the fixed order used by GeneWeb."""
    t, i = list(tokens), 0
    while i < len(t) and (t[i][0] in "{([" or t[i] in ("#nick", "#alias", "#salias", "#image", "#photo")):
        step = 1 if t[i][0] in "{([" else 2
        person.head += t[i:i + step]
        i += step
    if i < len(t) and t[i] in ("#apubl", "#apriv", "#semipub", "#afriend"):
        person.access, i = t[i], i + 1

    def labels(*names):
        nonlocal i
        for name in names:
            if i + 1 < len(t) and t[i] == "#" + name:
                person.info[name], i = t[i + 1], i + 2

    labels("occu", "src")
    if i < len(t) and is_date(t[i]):
        person.info["birth"], i = t[i], i + 1
    labels("bp", "bn", "bs")
    if i < len(t) and t[i][0] == "!":
        person.info["bapt"], i = t[i][1:], i + 1
    labels("pp", "pn", "ps")
    if i < len(t) and (t[i] in ("?", "mj", "od", "nd") or is_date(t[i]) or re.match(r"[kmes][~?<>]?-?\d", t[i])):
        person.info["death"], i = t[i], i + 1
    labels("dp", "dn", "ds")
    if i < len(t) and t[i] in ("#buri", "#crem"):
        person.info["buri_kind"], person.info["buri"], i = t[i], "", i + 1
        if i < len(t) and is_date(t[i]):
            person.info["buri"], i = t[i], i + 1
    labels("rp", "rn", "rs")
    if i != len(t):
        raise FormatError(" ".join(tokens))


def write_info(p):
    x = p.info
    out = p.head + ([p.access] if p.access else [])

    def labels(*names):
        for name in names:
            if x.get(name):
                out.extend(("#" + name, x[name]))

    labels("occu", "src")
    if x.get("birth"):
        out.append(x["birth"])
    elif x.get("death") and is_date(x["death"]) and x.get("bapt") is None:
        out.append("0")   # otherwise the first date would be read as the birth
    labels("bp", "bn", "bs")
    if x.get("bapt") is not None:
        out.append("!" + (x["bapt"] or "0"))
    labels("pp", "pn", "ps")
    if x.get("death"):
        out.append(x["death"])
    labels("dp", "dn", "ds")
    if x.get("buri") is not None:
        out.append(x.get("buri_kind", "#buri"))
        if x["buri"]:
            out.append(x["buri"])
    labels("rp", "rn", "rs")
    return out


class Tree:
    def __init__(self):
        self.persons, self.blocks = {}, []   # blocks: (kind, object) in file order

    def person(self, surname, given, occ=None):
        if occ is None:
            given, occ = split_name(given)
        return self.persons.setdefault((surname, given, occ), Person(surname, given, occ))

    def families(self):
        return [b for k, b in self.blocks if k == "fam"]


def read_event_block(lines, i, end):
    events = []
    while lines[i] != end:
        if lines[i].startswith("#"):
            events.append([lines[i]])
        elif events:
            events[-1].append(lines[i])
        else:
            raise FormatError(lines[i])
        i += 1
    return events, i + 1


def read_family(tree, lines, i):
    fam, tokens = Family(), lines[i].split()[1:]
    cut = next((n for n, t in enumerate(tokens) if n >= 2 and t[0] == "+"), None)
    if cut is None:
        raise FormatError(lines[i])
    father, rest = tokens[:cut], tokens[cut:]
    n = 1
    if n < len(rest) and rest[n].startswith("#") and rest[n] not in ("#mp", "#mn", "#ms", "#sep"):
        n += 1
        if n < len(rest) and re.fullmatch(r"[mf?]{2}", rest[n]) and rest[n] != "??":
            n += 1
    while n < len(rest) and rest[n] in ("#mp", "#mn", "#ms"):
        n += 2
    if n < len(rest) and (rest[n] == "#sep" or rest[n][0] == "-"):
        n += 1
    fam.wedding, mother = rest[:n], rest[n:]
    for side, part in enumerate((father, mother)):
        if len(part) < 2:
            raise FormatError(lines[i])
        if part[0] == "?":
            fam.bogus[side] = " ".join(part)
            continue
        person = fam.members[side] = tree.person(part[0], part[1])
        person.sex = person.sex or "MF"[side]
        if part[2:]:
            read_info(person, part[2:])
            fam.defines[side] = person.defined = True
    i += 1
    while i < len(lines) and re.match(r"(wit:?|src|csrc|cbp|comm)( |$)", lines[i]):
        fam.lines.append(lines[i])
        i += 1
    if i < len(lines) and lines[i] == "fevt":
        fam.has_events = True
        fam.events, i = read_event_block(lines, i + 1, "end fevt")
    if i < len(lines) and lines[i] == "beg":
        fam.has_children, i = True, i + 1
        while lines[i] != "end":
            t = lines[i].split()
            sex, t = (t[1], t[2:]) if t[1] in ("h", "m", "f") else (None, t[1:])
            own = len(t) > 1 and t[1][0] not in "<>!~?-0123456789{#(["
            surname = t[1] if own else (father[0])
            person = tree.person(surname, t[0])
            person.sex = {"h": "M", "m": "M", "f": "F"}.get(sex)
            read_info(person, t[2 if own else 1:])
            person.defined = True
            fam.children.append(person)
            i += 1
        i += 1
    tree.blocks.append(("fam", fam))
    return i


def read_gw(text):
    tree, lines, i = Tree(), text.split("\n"), 0
    while i < len(lines):
        line = lines[i]
        if line.startswith("fam "):
            i = read_family(tree, lines, i)
        elif line.startswith("pevt "):
            person = tree.person(*line.split()[1:3])
            person.events, i = read_event_block(lines, i + 1, "end pevt")
            person.has_block = True
            tree.blocks.append(("pevt", person))
        elif re.match(r"(notes|rel) \S+ \S+$", line):
            kind, end = line.split()[0], None
            end = "end notes" if kind == "notes" else "end"
            stop = lines.index(end, i)
            tree.blocks.append((kind, [tree.person(*line.split()[1:3]), lines[i + 1:stop + 1]]))
            i = stop + 1
        elif not line or line == "gwplus" or line.startswith("encoding:"):
            tree.blocks.append(("raw", line))
            i += 1
        elif re.match(r"(notes-db|page-ext|wizard-note)", line):
            stop = lines.index("end " + line.split()[0], i)
            tree.blocks += [("raw", x) for x in lines[i:stop + 1]]
            i = stop + 1
        else:
            raise FormatError(line)
    return tree


# ---------- writing ----------

def write_family(fam):
    sides = []
    for side in (0, 1):
        p = fam.members[side]
        if not p:
            sides.append(fam.bogus[side])
        elif fam.defines[side]:
            sides.append(" ".join([p.ref()] + (write_info(p) or ["0"])))
        else:
            sides.append(p.ref())
    out = [" ".join(["fam", sides[0]] + fam.wedding + [sides[1]])] + fam.lines
    if fam.has_events:
        out += ["fevt"] + [line for e in fam.events for line in e] + ["end fevt"]
    if fam.has_children:
        surname = fam.members[0].surname if fam.members[0] else "?"
        out.append("beg")
        for c in fam.children:
            sex = {"M": "h ", "F": "f "}.get(c.sex, "")
            given = c.given + (f".{c.occ}" if c.occ else "")
            out.append(" ".join([f"- {sex}{given}"] + ([] if c.surname == surname else [c.surname]) + write_info(c)))
        out.append("end")
    return out


def write_gw(tree):
    out = []
    for kind, b in tree.blocks:
        if kind == "raw":
            out.append(b)
        elif kind == "fam":
            out += write_family(b)
        elif kind == "pevt":
            out += [f"pevt {b.ref()}"] + [line for e in b.events for line in e] + ["end pevt"]
        else:
            out += [f"{kind} {b[0].ref()}"] + b[1]
    return "\n".join(out)


# ---------- matching the .gw file with the .ged file ----------

def digits(date):
    return tuple(int(n) for n in re.findall(r"\d+", date or ""))


def ged_digits(text):
    return digits(gw_date(text) or "")


def refine(labels, links):
    """Colour refinement: a person is identified by its own data, then by its relatives, step by step."""
    for _ in range(12):
        new = {k: hash((labels[k], tuple(sorted((r, labels[o]) for r, o in links[k])))) for k in labels}
        if len(set(new.values())) == len(set(labels.values())):
            return new
        labels = new
    return labels


def match_exports(tree, records):
    """Gives each person of the .gw file its GEDCOM identifier; returns the identifiers left unmatched.

    Spouses without a name ("? ?" in the .gw file) are not persons there: they are left out.
    """
    labels, links, families = {}, defaultdict(list), []
    for r in records:
        if r["tag"] == "INDI":
            name = name_key((ged.child(r, "NAME") or {"value": ""})["value"])
            if not name:
                continue
            dates = tuple(ged_digits((ged.child(ged.child(r, t), "DATE") or {"value": ""})["value"])
                          if ged.child(r, t) else () for t in ("BIRT", "DEAT"))
            labels[r["xref"]] = hash((name,) + dates)
        elif r["tag"] == "FAM":
            get = {t: [c["value"] for c in r["children"] if c["tag"] == t] for t in ("HUSB", "WIFE", "CHIL")}
            families.append((get["HUSB"], get["WIFE"], get["CHIL"]))
    for p in tree.persons.values():
        dates = tuple(tuple(n for n in digits(p.info.get(k)) if n) for k in ("birth", "death"))
        labels[id(p)] = hash((name_key(p.label()),) + dates)
    for f in tree.families():
        families.append(([id(p) for p in f.members[:1] if p], [id(p) for p in f.members[1:] if p],
                         [id(c) for c in f.children]))
    for group in families:
        husb, wife, chil = ([x for x in g if x in labels] for g in group)
        for role, group, others in (("p", husb + wife, chil), ("c", chil, husb + wife), ("w", husb, wife),
                                    ("h", wife, husb), ("s", chil, chil)):
            for a in group:
                links[a] += [(role, b) for b in others if b != a]
    by_id = {id(p): p for p in tree.persons.values()}
    while True:
        labels = refine(labels, links)
        classes = defaultdict(lambda: ([], []))
        for k, v in labels.items():
            classes[v][k in by_id].append(k)
        tie = None
        for a, b in classes.values():
            if len(a) == len(b) == 1:
                by_id[b[0]].ged_id = a[0]
            elif len(a) == len(b) and tie is None:
                tie = (sorted(a)[0], b[0])
        if tie is None:
            break
        labels[tie[0]] = labels[tie[1]] = hash(("tie", tie[0]))  # perfect twins: any pairing is right
    found = {p.ged_id for p in by_id.values() if p.ged_id}
    return [x for x in labels if x not in by_id and x not in found]


# ---------- database ----------

class Database:
    def __init__(self, path):
        self.conn = c = sqlite3.connect(f"file:{Path(path).resolve().as_posix()}?mode=ro", uri=True)
        c.row_factory = sqlite3.Row
        c.execute("BEGIN")  # one consistent view, even if another agent writes meanwhile
        self.persons = {r["id"]: r for r in c.execute("SELECT * FROM persons ORDER BY id")
                        if name_key(" ".join(r[k] or "" for k in ("given_names", "surname")))
                        or name_key(r["full_name"]) not in ("", "sans nom")}
        self.events, self.parents, self.couples = defaultdict(list), defaultdict(set), []
        for r in c.execute("SELECT * FROM events ORDER BY id"):
            self.events[r["person_id"], r["kind"]].append(r)
        for r in c.execute("SELECT * FROM relations ORDER BY id"):
            if r["kind"] == "parent":
                if r["person_a"] not in self.persons or r["person_b"] not in self.persons:
                    continue
                self.parents[r["person_b"]].add(r["person_a"])
            elif r["kind"] in ("époux", "union"):
                pair = frozenset((r["person_a"], r["person_b"]))
                pair = frozenset(i for i in pair if i in self.persons)   # a spouse without a name is "? ?"
                if pair and pair not in self.couples:
                    self.couples.append(pair)
        self.proofs, self.links = defaultdict(list), defaultdict(list)
        for r in c.execute("""SELECT e.*, s.label, s.url, s.reference, r.person_a, r.person_b, r.kind AS link
                              FROM evidence e LEFT JOIN sources s ON s.id=e.source_id
                              LEFT JOIN relations r ON r.id=e.relation_id ORDER BY e.certainty, e.id"""):
            if re.match(r"\s*\[(RÉFUTÉ|CORRIGÉ)", r["notes"] or ""):
                continue
            if r["event_id"]:
                self.proofs[r["event_id"]].append(r)
            if r["relation_id"]:
                self.links[r["person_b"] if r["link"] == "parent" else None].append(r)

    def rank(self, event):
        return min(("ABC".index(p["certainty"]) for p in self.proofs[event["id"]]), default=3)


def source_text(proofs, existing=""):
    """Sources found by the investigation, to add after those already in the tree."""
    known, texts = decode(existing) if existing else "", []
    for p in proofs:
        if p["reader"] == "import" or not p["label"]:
            continue
        url = p["url"] if p["url"] and p["url"] not in p["label"] else None
        reference = p["reference"] if p["reference"] and p["reference"] not in p["label"] else None
        text = " - ".join(x for x in (p["label"], reference, url) if x)
        text = " ".join(text.split()) + f" ({tr('gnt.level_' + p['certainty'])})"
        if text not in texts and text not in known and not (url and url in known):
            texts.append(text)
    return " ; ".join(([known] if known else []) + texts[:MAX_SOURCES])


def other_values(values, date, place):
    """Values set aside, for a note; those that only say less than the value kept are not repeated."""
    out = []
    for d, pl in values:
        text = f"{gw_date(d) or ''} {pl or ''}".strip()
        if text and not (d in (None, "", date) and pl in (None, "", place)) and text not in out:
            out.append(text)
    return out


# ---------- update ----------

def merged_source(proofs, old, changed, date):
    """Source à écrire : celles des preuves, plus l'ancienne tant qu'elle ne donnait pas une autre date."""
    new_date = changed and gw_date(date) != old.get("date", "")
    source = source_text(proofs, "" if new_date and date else old.get("s", ""))
    if not source and old.get("s"):
        source = decode(old["s"])
    return source

class Update:
    def __init__(self, tree, records, db):
        self.tree, self.db = tree, db
        self.report = defaultdict(list)
        self.records = {r["xref"]: r for r in records if r["tag"] == "INDI"}
        self.fam_records = [r for r in records if r["tag"] == "FAM"]
        # Relevé avant toute modification de l'arbre : seuls les doublons nouveaux seront signalés.
        names = Counter((name_key(decode(p.surname)), name_key(decode(p.given)), p.occ) for p in tree.persons.values())
        self.old_duplicates = {k for k, n in names.items() if n > 1}
        self.missing = match_exports(tree, records)
        self.by_db = {}

    def run(self):
        by_ged = {r["gedcom_id"]: r["id"] for r in self.db.persons.values() if r["gedcom_id"]}
        for p in self.tree.persons.values():
            p.db_id = by_ged.get(p.ged_id)
            if p.db_id:
                self.by_db[p.db_id] = p
        absent = [p for p in self.tree.persons.values() if p.ged_id is None]
        if self.missing or absent:
            raise FormatError(tr("gnt.unmatched", n=len(self.missing) + len(absent)))
        self.weddings_before = self.original_weddings()
        self.remove_persons()
        self.names()
        self.add_persons()
        self.families()
        for db_id, p in self.by_db.items():
            for kind in PERSON_EVENTS:
                self.person_event(p, kind)
            self.other_events(p)
        self.weddings()
        self.new_person_details()
        self.place_definitions()

    # persons

    def remove_persons(self):
        gone = {id(p) for p in self.tree.persons.values() if not p.db_id}
        self.report["removed"] = [f"{p.label()} ({p.ged_id})" for p in self.tree.persons.values() if id(p) in gone]
        self.gone = gone
        self.tree.blocks = [(k, b) for k, b in self.tree.blocks
                            if not (k == "pevt" and id(b) in gone or k in ("notes", "rel") and id(b[0]) in gone)]
        self.tree.persons = {k: p for k, p in self.tree.persons.items() if id(p) not in gone}

    def free_number(self, surname, given, person=None):
        key = name_key(decode(surname)), name_key(decode(given))
        used = {p.occ for p in self.tree.persons.values()
                if p is not person and (name_key(decode(p.surname)), name_key(decode(p.given))) == key}
        return next(n for n in range(len(used) + 1) if n not in used)

    @staticmethod
    def db_name(row):
        given, surname = row["given_names"] or "", row["surname"] or ""
        if not (given or surname):
            given = row["full_name"]
        return encode(surname or "NN", True), encode(given or "NN", True)

    def names(self):
        for db_id, p in self.by_db.items():
            row = self.db.persons[db_id]
            node = ged.child(self.records[p.ged_id], "NAME")
            m = re.match(r"^(.*?)\s*/([^/]*)/", node["value"] if node else "")
            before = (m[1].strip(), m[2].strip()) if m else ("", "")
            if before != (row["given_names"] or "", row["surname"] or ""):
                old = p.label()
                del self.tree.persons[p.key]
                old_ref = p.ref()
                p.surname, p.given = self.db_name(row)
                p.occ = self.free_number(p.surname, p.given, p)
                self.tree.persons[p.key] = p
                self.report["renamed"].append(f"{old} -> {p.label()}")
                self.rename_references(old_ref, p.ref())
            p.sex = row["sex"] if row["sex"] in ("M", "F") else p.sex

    def rename_references(self, old, new):
        def fix(line):
            if re.match(r"(wit|- (adop|reco|cand|godp|fost))\b", line):
                return re.sub(rf"(?<= ){re.escape(old)}(?= |$)", lambda _: new, line)
            return line
        for kind, b in self.tree.blocks:
            if kind == "rel":
                b[1] = [fix(line) for line in b[1]]
            elif kind == "fam":
                b.lines = [fix(line) for line in b.lines]
                b.events = [[fix(line) for line in e] for e in b.events]
            elif kind == "pevt":
                b.events = [[fix(line) for line in e] for e in b.events]

    def add_persons(self):
        for db_id, row in self.db.persons.items():
            if db_id in self.by_db:
                continue
            surname, given = self.db_name(row)
            p = self.tree.person(surname, given, self.free_number(surname, given))
            p.db_id, p.sex = db_id, row["sex"] if row["sex"] in ("M", "F") else None
            self.by_db[db_id] = p
            self.report["added"].append(f"{p.label()} (n°{db_id})")

    # families

    def families(self):
        wanted = {}
        for pair in self.db.couples:
            wanted.setdefault(pair, [])
        for child, parents in self.db.parents.items():
            if len(parents) > 2:
                raise FormatError(tr("gnt.parents", id=child))
            wanted.setdefault(frozenset(parents), []).append(child)
        old = self.tree.families()
        for f in old:
            f.before = frozenset(p.db_id for p in f.members if p and id(p) not in self.gone)
            f.lost = any(p and id(p) in self.gone for p in f.members)
            f.kids = [c.db_id for c in f.children if id(c) not in self.gone]
        kept, by_key = [], defaultdict(list)
        for f in old:
            alone = not f.before and not any(c in self.db.parents for c in f.kids)   # children without parents
            # "X and an unknown spouse": if all the children now have two known parents, the family is reused below
            moved = len(f.before) == 1 and f.kids and not set(f.kids) & set(wanted.get(f.before, []))
            if not f.lost and not moved and (f.before in wanted or not f.kids and len(f.before) < 2 or alone):
                by_key[f.before].append(f)
                kept.append(f)
        left = [f for f in old if f not in kept]
        for key in wanted:           # a family that gained or changed a parent keeps its own data
            if key not in by_key:
                same = [f for f in left if set(f.kids) & set(wanted[key])] if wanted[key] else []
                if same:
                    f = max(same, key=lambda f: len(set(f.kids) & set(wanted[key])))
                    left.remove(f)
                    by_key[key].append(f)
                    self.report["families_changed"].append(self.family_label(key))
        for f in left:
            self.expand_common(f)
            if f.members[0] or f.members[1] or f.kids:
                self.report["families_removed"].append(" x ".join(p.label() for p in f.members if p) or "?")
        self.tree.blocks = [(k, b) for k, b in self.tree.blocks if k != "fam" or b not in left]
        self.new_families = []
        for key, children in wanted.items():
            group = by_key[key]
            if not group and not children and len(key) < 2:
                continue
            if not group:
                f = Family()
                f.before, f.kids = frozenset(), []
                self.new_families.append(f)
                self.tree.blocks += [("raw", ""), ("fam", f)]
                group.append(f)
                self.report["families_added"].append(self.family_label(key))
            first = group[0]
            if first.before != key or not first.kids and not any(first.members):
                self.set_members(first, key)
            place = {c: f for f in group for c in f.kids}
            for f in group:
                order = [c for c in f.kids if c in children]
                for c in children:
                    if place.get(c, first) is f and c not in order:
                        self.insert_child(order, c)
                if order != f.kids:
                    self.expand_common(f)
                f.children = [self.by_db[c] for c in order]
                f.has_children = bool(order)

    @staticmethod
    def expand_common(f):
        """cbp and csrc give a birth place and a source to all the children: write them on each child instead,
        so that a child added to the family does not inherit them and a child that leaves it keeps them."""
        for line in f.lines:
            word, _, value = line.partition(" ")
            for c in f.children if word in ("cbp", "csrc") else ():
                name = "bp" if word == "cbp" else "src"
                c.info[name] = c.info.get(name) or value
        f.lines = [line for line in f.lines if line.split(" ")[0] not in ("cbp", "csrc")]

    def family_label(self, key):
        return " x ".join(self.by_db[i].label() for i in sorted(key))

    def set_members(self, f, key):
        people = [self.by_db[i] for i in sorted(key)]
        if len(people) == 2:
            if people[0].sex == "F" and people[1].sex != "F" or people[1].sex == "M" and people[0].sex != "M":
                people.reverse()
            if people[0].sex == people[1].sex and people[0].sex:
                raise FormatError(tr("gnt.same_sex", couple=self.family_label(key)))
        else:
            people.insert(0 if people[0].sex == "F" else 1, None)
        f.members = people
        for side, p in enumerate(people):
            if p and f.bogus[side] != "? ?":
                f.bogus[side] = "? ?"

    def year(self, db_id):
        for kind in ("naissance", "baptême"):
            for e in self.db.events[db_id, kind]:
                m = re.search(r"\d{3,4}", e["date"] or "")
                if m:
                    return int(m[0])
        return None

    def insert_child(self, order, child):
        year = self.year(child)
        for i, other in enumerate(order):
            if year and (self.year(other) or 0) > year:
                order.insert(i, child)
                return
        order.append(child)

    # events of a person

    def original(self, p, kind):
        if not p.ged_id:
            return []
        return [ged.event_row(n) for n in self.records[p.ged_id]["children"] if ged.EVENT_KINDS.get(n["tag"]) == kind]

    def best(self, rows, before):
        def order(e):
            precise = len(digits(gw_date(e["date"]) or ""))
            same = (e["date"], e["place"]) in before
            return self.db.rank(e), not same, -min(precise, 3), not e["place"], e["id"]
        return min(rows, key=order)

    def person_event(self, p, kind):
        rows = self.db.events[p.db_id, kind]
        before = [(d, pl) for d, pl, _ in self.original(p, kind)]
        tag, date_key, place_key, source_key = PERSON_EVENTS[kind]
        if not rows:
            if before:
                self.report["not_removed"].append(f"{p.label()} : {kind}")
            return
        for e in rows:
            if gw_date(e["date"]) is None:
                raise FormatError(tr("gnt.date", date=e["date"], name=p.label()))
        unique = {(e["date"], e["place"]) for e in rows}
        if kind in ("baptême", "inhumation") and before and len(unique) > len(before):
            self.report["ignored"].append(f"{p.label()} : {kind} x{len(unique)}")
        chosen = self.best(rows, before)
        changed = (chosen["date"], chosen["place"]) not in before
        proofs = [x for e in rows if (e["date"], e["place"]) == (chosen["date"], chosen["place"])
                  for x in self.db.proofs[e["id"]] if changed or x["certainty"] == "A"]
        event = next((e for e in p.events if e[0].split()[0] == tag), None)
        old = self.parse_event(event[0]) if event else {}
        source = merged_source(proofs, old, changed, chosen["date"])
        if changed:
            others = other_values([(o["date"], o["place"]) for o in rows] + before, chosen["date"], chosen["place"])
            self.report["events_changed" if before else "events_added"].append(
                f"{p.label()} : {kind} {chosen['date'] or ''} {chosen['place'] or ''}"
                + (f" [{' | '.join(others)}]" if others else ""))
        elif source == decode(old.get("s", "")):
            return
        else:
            others = []
            self.report["sources_added"].append(f"{p.label()} : {kind}")
        date = gw_date(chosen["date"]) if changed else old.get("date", "")
        place = encode(chosen["place"]) if changed and chosen["place"] else "" if changed else old.get("p", "")
        if event is None:
            event = ["#"]
            at = len(p.events) if kind != "naissance" else 0
            if kind == "baptême":
                at = sum(e[0].split()[0] == "#birt" for e in p.events)
            p.events.insert(at, event)
        event[0] = self.format_event(tag, date, place, old.get("c", ""), source)
        if others:
            event.append("note " + tr("gnt.other", values=" ; ".join(others)))
        p.info[date_key] = date
        if kind == "décès" and not date:
            p.info[date_key] = "od"
        for key, value in ((place_key, place), (source_key, encode(source) if source else "")):
            p.info[key] = value

    @staticmethod
    def parse_event(line):
        t, out, i = line.split(), {}, 1
        if i < len(t) and is_date(t[i]):
            out["date"], i = t[i], 2
        while i + 1 < len(t):
            out[t[i][1:]], i = t[i + 1], i + 2
        if i != len(t):
            raise FormatError(line)
        return out

    @staticmethod
    def format_event(tag, date, place, cause, source):
        parts = [tag] + ([date] if date else [])
        for label, value in (("#p", place), ("#c", cause), ("#s", encode(source) if source else "")):
            if value:
                parts += [label, value]
        return " ".join(parts)

    def other_events(self, p):
        rows = self.db.events[p.db_id, "profession"]
        before = [d for _, _, d in self.original(p, "profession") if d]
        now = []
        for e in rows:
            text = " ; ".join(x for x in (e["details"] or "").split(" ; ") if not re.match(r"Valeur|Ancienne", x))
            text = " ".join(text.split())
            if text and text.lower() not in (x.lower() for x in now):
                now.append(text)
        if now and set(now) != set(before):
            p.info["occu"] = encode(", ".join(now))
            self.report["events_added"].append(f"{p.label()} : profession {', '.join(now)}")
        for kind, tag in OTHER_EVENTS.items():
            known = [(d, pl) for d, pl, _ in self.original(p, kind)]
            for e in self.db.events[p.db_id, kind]:
                if (e["date"], e["place"]) not in known:
                    p.events.append([self.format_event(tag, gw_date(e["date"]) or "",
                                                       encode(e["place"]) if e["place"] else "", "",
                                                       source_text(self.db.proofs[e["id"]]))])
                    self.report["events_added"].append(f"{p.label()} : {kind} {e['date'] or ''}")

    # weddings

    def original_weddings(self):
        """Weddings of the downloaded tree: {members: [(date, place)]}, with database identifiers."""
        out = defaultdict(list)
        ids = {p.ged_id: p.db_id for p in self.tree.persons.values()}
        for f in self.fam_records:
            members = frozenset(i for i in (ids.get(c["value"]) for c in f["children"]
                                            if c["tag"] in ("HUSB", "WIFE")) if i)
            marr = ged.child(f, "MARR")
            if marr:
                out[members].append(ged.event_row(marr)[:2])
        return out

    def weddings(self):
        used = defaultdict(set)
        for members, values in self.weddings_before.items():
            for m in members:
                used[m].update(v for v in values if any(v))
        fams_of = Counter(p.db_id for f in self.tree.families() for p in f.members if p)
        for f in self.tree.families():
            ids = [p.db_id for p in f.members if p]
            if not ids:
                continue
            mine = [v for v in self.weddings_before.get(frozenset(ids), []) if any(v)]
            rows = [[e for e in self.db.events[i, "mariage"] if e["date"] or e["place"]] for i in ids]
            values = [{(e["date"], e["place"]) for e in r} for r in rows]
            common = set.intersection(*values) if values else set()
            choice = {v for v in common if v in mine or all(v not in used[i] for i in ids)}
            if not choice:
                choice = {v for i, vs in zip(ids, values) if fams_of[i] == 1
                          for v in vs if v in mine or v not in used[i]}
            if not choice:
                continue
            events = [e for r in rows for e in r if (e["date"], e["place"]) in choice]
            best = self.best(events, mine)
            for e in events:
                if gw_date(e["date"]) is None:
                    raise FormatError(tr("gnt.date", date=e["date"], name=self.family_label(ids)))
            self.set_wedding(f, ids, best, events, mine)

    def set_wedding(self, f, ids, best, events, mine):
        value = (best["date"], best["place"])
        changed = value not in mine
        proofs = {x["source_id"]: x for e in events if (e["date"], e["place"]) == value
                  for x in self.db.proofs[e["id"]] if changed or x["certainty"] == "A"}
        event = next((e for e in f.events if e[0].split()[0] in ("#marr", "#pacs")), None)
        old = self.parse_event(event[0]) if event else {}
        source = merged_source(proofs.values(), old, changed, best["date"])
        if not changed and source == decode(old.get("s", "")):
            return
        label = " x ".join(self.by_db[i].label() for i in ids)
        name = "events_changed" if changed and mine else "events_added" if changed else "sources_added"
        self.report[name].append(f"{label} : mariage {value[0] or ''} {value[1] or ''}")
        date = gw_date(best["date"]) if changed else old.get("date", "")
        place = (encode(best["place"]) if best["place"] else "") if changed else old.get("p", "")
        if event is None:
            event = ["#marr"]
            f.events.insert(0, event)
            f.has_events = True
        event[0] = self.format_event(event[0].split()[0], date, place, old.get("c", ""), source)
        others = other_values(mine, *value) if changed else []
        if others:
            event.append("note " + tr("gnt.other", values=" ; ".join(others)))
        tail = f.wedding[1:]
        end = tail[-1:] if tail and (tail[-1] == "#sep" or tail[-1][0] == "-") else []
        relation = tail[:2] if tail[:1] == ["#pacs"] else []
        f.wedding = ["+" + date] + relation + (["#mp", place] if place else []) \
            + (["#ms", encode(source)] if source else []) + end

    # end

    def new_person_details(self):
        family_years, children = defaultdict(list), defaultdict(list)
        for child, parents in self.db.parents.items():
            for parent in parents:
                children[parent].append(child)

        def descendants(db_id):
            found, todo = set(), [db_id]
            while todo:
                for c in children[todo.pop()]:
                    if c not in found:
                        found.add(c)
                        todo.append(c)
            return found

        for f in self.tree.families():
            years = [self.year(p.db_id) for p in f.members + f.children if p]
            wedding = re.search(r"\d{3,4}$", f.wedding[0])
            years += [int(wedding[0])] if wedding else []
            for p in f.members:
                if p:
                    family_years[p.db_id] += [y for y in years if y]
            older = [y for y in (self.year(p.db_id) for p in f.members if p) if y]
            older += [int(wedding[0])] if wedding else []
            for c in f.children:     # a child without any date: at most about 60 years after its parents
                family_years[c.db_id] += [y + 60 for y in older]
        for db_id, p in self.by_db.items():
            if p.ged_id:
                continue
            years = [int(y) for rows in PERSON_EVENTS for e in self.db.events[db_id, rows]
                     for y in re.findall(r"\b\d{3,4}\b", e["date"] or "")] + family_years[db_id]
            years += [y for y in map(self.year, descendants(db_id)) if y]
            if years and min(years) < PUBLIC_BEFORE:
                p.access = "#apubl"
                p.info["death"] = p.info.get("death") or "od"
                if not any(e[0].split()[0] == "#deat" for e in p.events):
                    p.events.append(["#deat"])
            else:
                p.access = "#apriv"
                self.report["private"].append(p.label())
            source = source_text(self.db.links[db_id])
            if source:
                p.info["src"] = encode(source)

    def place_definitions(self):
        """Each person must be described exactly once: as a child if possible, else as a spouse."""
        done = {id(c) for f in self.tree.families() for c in f.children}
        for keep in (True, False):   # first where it already was, then the first family found
            for f in self.tree.families():
                for side, p in enumerate(f.members):
                    if keep and f.defines[side]:
                        f.defines[side] = bool(p) and id(p) not in done
                    elif keep or not p or id(p) in done:
                        continue
                    else:
                        f.defines[side] = True
                    if f.defines[side]:
                        done.add(id(p))
        for p in self.tree.persons.values():
            if id(p) not in done:
                f = Family()
                side = 1 if p.sex == "F" else 0
                f.members[side], f.defines[side], f.wedding = p, True, ["+", "#noment"]
                self.tree.blocks += [("raw", ""), ("fam", f)]
                self.report["isolated"].append(p.label())
        for p in self.tree.persons.values():
            if p.events and not p.has_block:
                self.tree.blocks += [("raw", ""), ("pevt", p)]
                p.has_block = True


# ---------- control ----------

def control(text, update):
    """Reads the new file again and compares it with the database. Returns the list of problems."""
    db, tree, problems = update.db, read_gw(text), []
    ids = {p.key: p.db_id for p in update.tree.persons.values()}
    if set(tree.persons) != set(ids):
        problems.append(f"persons: {len(tree.persons)} / {len(ids)}")
    seen = Counter()
    parents = defaultdict(set)
    couples = set()
    for f in tree.families():
        members = [ids.get(p.key) for p in f.members if p]
        couples.add(frozenset(members))
        for side, p in enumerate(f.members):
            seen[p.key if p else None] += f.defines[side]
        for c in f.children:
            seen[c.key] += 1
            common = next((line[4:] for line in f.lines if line.startswith("cbp ")), None)
            event = next((Update.parse_event(e[0]) for e in c.events if e[0].split()[0] == "#birt"), None)
            place = c.info.get("bp") or common
            if event and place and decode(place) != decode(event.get("p", "")):
                problems.append(f"{c.label()} : birth place {decode(place)} / {decode(event.get('p', ''))}")
            parents[ids.get(c.key)].update(members)
    problems += [f"described {seen[k]} times: {k}" for k in tree.persons if seen[k] != 1]
    wanted = {c: p for c, p in db.parents.items() if p}
    for c in set(wanted) | {c for c, p in parents.items() if p}:
        if wanted.get(c, set()) != parents.get(c, set()):
            problems.append(f"parents of n°{c}: {sorted(parents.get(c, set()))} / {sorted(wanted.get(c, set()))}")
    problems += [f"couple missing: {sorted(pair)}" for pair in db.couples if len(pair) == 2 and pair not in couples]
    keys = Counter((name_key(decode(p.surname)), name_key(decode(p.given)), p.occ) for p in tree.persons.values())
    old = update.old_duplicates
    problems += [f"same name and number: {k}" for k, n in keys.items() if n > 1 and k not in old]
    for p in tree.persons.values():
        for kind, (tag, date_key, _, _) in PERSON_EVENTS.items():
            rows = db.events[ids.get(p.key), kind]
            dates = {gw_date(e["date"]) for e in rows}
            line = p.info.get(date_key) or ""
            block = next((Update.parse_event(e[0]).get("date", "") for e in p.events if e[0].split()[0] == tag), "")
            if p.events and digits(line) != digits(block) and digits(line) != (0,):
                problems.append(f"{p.label()} : {kind} {line} / {block}")
            if rows and any(dates) and digits(line) not in {digits(d) for d in dates}:
                problems.append(f"{p.label()} : {kind} {line} / {dates}")
    return problems


def access_counts(tree):
    return Counter(p.access or "-" for p in tree.persons.values())


def build(db_path, gw_path, ged_path):
    raw = Path(gw_path).read_bytes().decode("utf-8-sig").replace("\r\n", "\n")
    tree = read_gw(raw)
    if write_gw(tree) != raw:
        a, b = raw.split("\n"), write_gw(tree).split("\n")
        raise FormatError(next((f"{x!r} / {y!r}" for x, y in zip(a, b) if x != y), "?"))
    records = ged.parse_records(ged.read_text(Path(ged_path)))
    private = {id(p) for p in tree.persons.values() if p.access == "#apriv"}
    update = Update(tree, records, Database(db_path))
    try:
        update.run()
    finally:
        update.db.conn.close()
    text = write_gw(tree)
    problems = control(text, update)
    lost = [p.label() for p in tree.persons.values() if id(p) in private and p.access != "#apriv"]
    problems += [f"privacy lost: {name}" for name in lost]
    return text, update, problems


def main():
    args = i18n.init(sys.argv[1:])
    options = {}
    for name in ("--ged", "--rapport"):
        if name in args:
            i = args.index(name)
            options[name] = args[i + 1] if i + 1 < len(args) else ""
            del args[i:i + 2]
    if len(args) != 3:
        print(tr("gnt.help"), file=sys.stderr)
        return 2
    db_path, gw_path, out_path = map(Path, args)
    ged_path = Path(options.get("--ged") or gw_path.with_suffix(".ged"))
    if out_path.resolve() in (gw_path.resolve(), ged_path.resolve(), db_path.resolve()):
        print(tr("gnt.same_file"), file=sys.stderr)
        return 2
    try:
        text, update, problems = build(db_path, gw_path, ged_path)
    except (OSError, sqlite3.Error, FormatError) as error:
        print(tr("gnt.error", error=error), file=sys.stderr)
        return 1
    report = dict(update.report, problems=problems)
    if options.get("--rapport"):
        Path(options["--rapport"]).write_text(json.dumps(report, ensure_ascii=False, indent=1), encoding="utf-8")
    count = {k: len(update.report[k]) for k in (
        "added", "removed", "renamed", "families_added", "families_changed", "families_removed", "events_added",
        "events_changed", "sources_added", "not_removed", "ignored", "isolated")}
    print(tr("gnt.summary", persons=len(update.tree.persons), **count))
    print(tr("gnt.access", private=access_counts(update.tree)["#apriv"]))
    if problems:
        print(tr("gnt.problems", n=len(problems)), file=sys.stderr)
        for line in problems[:15]:
            print("  " + line, file=sys.stderr)
        return 1
    out_path.write_bytes(text.encode("utf-8"))
    print(tr("gnt.done", out=out_path))
    return 0


if __name__ == "__main__":
    sys.exit(main())
