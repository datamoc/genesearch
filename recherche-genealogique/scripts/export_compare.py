#!/usr/bin/env python3
"""Compare a local GeneWeb export with the investigation database, read-only.

The tool proposes possible missing parent/spouse links for human review. It never
writes to the database and never merges people automatically. A name alone is not
enough: a matching date or place is required, and ambiguous names are skipped.

Usage: python export_compare.py <base.db> <arbre.gw> [--limite N] [--details]
       [--json rapport.json]
"""
import json
import re
import sqlite3
import sys
import unicodedata
from dataclasses import dataclass, field
from pathlib import Path
from typing import Dict, Iterable, List, Optional, Sequence, Tuple

sys.path.insert(0, str(Path(__file__).parent))
import i18n  # noqa: E402
from i18n import tr  # noqa: E402


EVENT_KINDS = {
    "birt": "naissance", "bapt": "baptême", "deat": "décès", "buri": "inhumation",
    "marr": "mariage", "div": "divorce", "cens": "recensement", "pacs": "pacs",
}
VALUE_TAGS = {
    "p", "s", "src", "bp", "bs", "dp", "ds", "mp", "ms", "occu", "image",
    "noment", "id", "rp", "rs", "ps", "pp", "visionneuse",
}
FLAG_TAGS = {"apubl", "apriv"}
DATE_WORDS = {"?", "od", "+", "~", "ABT", "BEF", "AFT", "EST", "CAL", "BET"}


@dataclass
class Event:
    kind: str
    date: Optional[str] = None
    place: Optional[str] = None
    source: Optional[str] = None


@dataclass
class Person:
    full_name: str
    given_names: str
    surname: str
    sex: Optional[str] = None
    occurrence: Optional[int] = None
    events: List[Event] = field(default_factory=list)
    source: str = ""
    id: Optional[int] = None
    gedcom_id: Optional[str] = None


@dataclass
class Family:
    """A GeneWeb family; father/mother are legacy names for spouse 1/2, not genders."""
    header: str
    father: Optional[Person]
    mother: Optional[Person]
    marriage: Optional[Event]
    children: List[Person]
    source: str = ""


@dataclass
class GeneWebData:
    people: List[Person]
    families: List[Family]


@dataclass
class Match:
    status: str
    person: Optional[Person] = None
    basis: List[str] = field(default_factory=list)
    candidate_ids: List[int] = field(default_factory=list)


def _ascii(text: str) -> str:
    return unicodedata.normalize("NFKD", text or "").encode("ascii", "ignore").decode().casefold()


def occurrence(text: str) -> Tuple[str, Optional[int]]:
    """Remove a GeneWeb occurrence suffix such as .2, without using it as proof."""
    match = re.search(r"\.(\d+)$", text or "")
    if not match:
        return text, None
    return text[:match.start()], int(match.group(1))


def normalize_name(text: str) -> str:
    text, _ = occurrence((text or "").replace("_", " ").strip())
    return re.sub(r"[^a-z0-9]", "", _ascii(text))


def name_key(person: Person) -> str:
    return normalize_name(person.full_name)


def gw_name_key(person: Person) -> str:
    """GeneWeb writes surname first; keep this separate from database name order."""
    return normalize_name((person.surname + " " + person.given_names).strip())


def normalize_place(text: Optional[str]) -> str:
    if not text:
        return ""
    first = (text.replace("_", " ") or "").split(",")[0]
    return " ".join(re.sub(r"[^a-z0-9]+", " ", _ascii(first)).split())


def year_of(text: Optional[str]) -> Optional[int]:
    match = re.search(r"(?<!\d)(\d{4})(?!\d)", text or "")
    return int(match.group(1)) if match else None


def is_date_token(token: str) -> bool:
    if token in DATE_WORDS or token.startswith("+"):
        return True
    return bool(re.search(r"\d{4}", token) or re.search(r"\d{1,2}[/-]\d{1,2}[/-]\d{2,4}", token))


def make_person(surname: str, given: str, sex: Optional[str] = None) -> Person:
    surname, sur_occ = occurrence(surname.replace("_", " ").strip())
    given, given_occ = occurrence(given.replace("_", " ").strip())
    occ = given_occ if given_occ is not None else sur_occ
    full = " ".join(part for part in (given, surname) if part)
    return Person(full, given, surname, sex, occ)


def person_from_gw_header(text: str, sex: Optional[str] = None) -> Optional[Person]:
    # Split on literal whitespace first: an underscore can be part of a compound
    # surname (ALPHA_BETA), not a separator between surname and given names.
    tokens = (text or "").split()
    if len(tokens) < 2 or tokens[0] == "?":
        return None
    return make_person(tokens[0], " ".join(tokens[1:]), sex)


def mask_tags(tokens: Sequence[str]) -> List[Tuple[str, bool]]:
    """Return (token, is_tag_or_tag_value), assuming GeneWeb's underscore escaping.

    GeneWeb normally escapes spaces in values with underscores. If a producer uses
    unescaped multi-word values, the conservative matcher can reject the family
    rather than guessing which token is a person's name.
    """
    result: List[Tuple[str, bool]] = []
    i = 0
    while i < len(tokens):
        token = tokens[i]
        if not token.startswith("#"):
            result.append((token, False))
            i += 1
            continue
        result.append((token, True))
        tag = token[1:].split(":", 1)[0]
        if tag not in FLAG_TAGS and tag in VALUE_TAGS and i + 1 < len(tokens):
            result.append((tokens[i + 1], True))
            i += 2
        else:
            i += 1
    return result


def tag_values(tokens: Sequence[str], *tags: str) -> List[str]:
    values: List[str] = []
    wanted = set(tags)
    for i, token in enumerate(tokens[:-1]):
        if token.startswith("#") and token[1:].split(":", 1)[0] in wanted:
            values.append(tokens[i + 1].replace("_", " "))
    return values


def merge_events(target: Person, events: Iterable[Event]) -> None:
    seen = {(e.kind, e.date, e.place, e.source) for e in target.events}
    for event in events:
        key = (event.kind, event.date, event.place, event.source)
        if key not in seen:
            target.events.append(event)
            seen.add(key)


def parse_pevt(lines: Sequence[str], start: int) -> Tuple[Person, int]:
    person = person_from_gw_header(lines[start][5:].strip())
    if person is None:
        person = Person("?", "?", "?")
    i = start + 1
    while i < len(lines) and lines[i] != "end pevt":
        line = lines[i]
        if line.startswith("#"):
            tokens = line.split()
            tag = tokens[0][1:].split(":", 1)[0]
            kind = EVENT_KINDS.get(tag)
            if kind:
                date_tokens: List[str] = []
                for token in tokens[1:]:
                    if token.startswith("#"):
                        break
                    date_tokens.append(token)
                date = " ".join(date_tokens).strip() or None
                place = next(iter(tag_values(tokens, "p", "bp" if kind == "naissance" else "dp")), None)
                source = next(iter(tag_values(tokens, "s", "src", "bs" if kind == "naissance" else "ds")), None)
                person.events.append(Event(kind, date, place, source))
                if source:
                    person.source = source
        i += 1
    return person, min(i + 1, len(lines))


def parse_child(line: str, surname: str, people_by_name: Optional[Dict[str, List[Person]]] = None) -> Optional[Person]:
    match = re.match(r"^- ([hf])\s+(.*)$", line)
    if not match:
        return None
    sex = "M" if match.group(1) == "h" else "F"
    tokens = match.group(2).split()
    masked = mask_tags(tokens)
    given_tokens: List[str] = []
    for token, hidden in masked:
        if hidden or is_date_token(token):
            break
        given_tokens.append(token)
    if not given_tokens:
        return None
    default = make_person(surname, " ".join(given_tokens), sex)
    # A child can carry an explicit surname different from the family name:
    # « - f Marie EXEMPLE … » in a FICTIF family. Use pevt only to recognize
    # complete names; if several interpretations exist, reject the line.
    index = people_by_name or {}
    interpretations: Dict[str, Person] = {}
    if gw_name_key(default) in index:
        interpretations[gw_name_key(default)] = default
    for split in range(1, len(given_tokens)):
        candidate = make_person(" ".join(given_tokens[split:]), " ".join(given_tokens[:split]), sex)
        key = gw_name_key(candidate)
        if key in index:
            interpretations[key] = candidate
    if len(interpretations) > 1:
        return None
    person = next(iter(interpretations.values())) if interpretations else default
    # Bare dates in a child line are birth date, then death date.
    bare_dates = [token for token, hidden in masked if not hidden and is_date_token(token) and year_of(token)]
    birth_date = bare_dates[0] if bare_dates else None
    death_date = bare_dates[1] if len(bare_dates) > 1 else None
    birth_place = next(iter(tag_values(tokens, "bp")), None)
    death_place = next(iter(tag_values(tokens, "dp")), None)
    birth_source = next(iter(tag_values(tokens, "bs", "src", "s")), None)
    death_source = next(iter(tag_values(tokens, "ds", "src", "s")), None)
    if birth_date or birth_place or birth_source:
        person.events.append(Event("naissance", birth_date, birth_place, birth_source))
    if death_date or death_place or death_source:
        person.events.append(Event("décès", death_date, death_place, death_source))
    person.source = birth_source or death_source or ""
    return person


def parse_family(lines: Sequence[str], start: int, people_by_name: Dict[str, List[Person]]) -> Tuple[Family, int]:
    header = lines[start][4:].strip()
    tokens = header.split()
    masked = mask_tags(tokens)
    father_tokens: List[str] = []
    for token, hidden in masked:
        if hidden or token.startswith("+") or is_date_token(token):
            break
        father_tokens.append(token)
    father = person_from_gw_header(" ".join(father_tokens)) if father_tokens else None

    # Find the spouse by looking up complete surname-first names in the pevt index.
    # Tag values are masked, so URLs and source labels cannot become spouses.
    spouse_candidates: List[Tuple[int, int, Person]] = []
    for i, (token, hidden) in enumerate(masked):
        if hidden or token.startswith("+") or is_date_token(token) or i < len(father_tokens):
            continue
        for j in range(i + 2, min(len(masked), i + 8) + 1):
            sequence = masked[i:j]
            if any(hidden or part.startswith("+") or is_date_token(part) for part, hidden in sequence):
                break
            candidate = person_from_gw_header(" ".join(part for part, _ in sequence))
            if candidate and gw_name_key(candidate) in people_by_name:
                spouse_candidates.append((i, j, candidate))
    mother: Optional[Person] = None
    if spouse_candidates:
        # Prefer the longest complete name; reject ties instead of guessing.
        longest = max(j - i for i, j, _ in spouse_candidates)
        best = [candidate for i, j, candidate in spouse_candidates if j - i == longest]
        if len(best) == 1:
            mother = best[0]
            # GeneWeb family order does not establish which spouse is the father.
            mother.sex = None

    marriage_date = next((token[1:] for token, hidden in masked if not hidden and token.startswith("+") and len(token) > 1), None)
    marriage_place = next(iter(tag_values(tokens, "mp")), None)
    marriage_source = next(iter(tag_values(tokens, "ms", "src")), None)
    marriage = Event("mariage", marriage_date, marriage_place, marriage_source) if marriage_date or marriage_place or marriage_source else None
    source = marriage_source or ""
    children: List[Person] = []
    i = start + 1
    in_fevt = False
    in_children = False
    children_seen = False
    while i < len(lines) and not lines[i].startswith("fam "):
        line = lines[i]
        if line == "fevt":
            in_fevt = True
        elif line == "end fevt":
            in_fevt = False
        elif line == "beg" and not in_fevt and not children_seen:
            in_children = True
            children_seen = True
        elif line == "end" and in_children:
            in_children = False
        elif in_children and line.startswith(("- h ", "- f ")) and father:
            child = parse_child(line, father.surname, people_by_name)
            if child:
                children.append(child)
        i += 1
    family = Family(header, father, mother, marriage, children, source)
    return family, i


def parse_geneweb(path: Path) -> GeneWebData:
    lines = path.read_text(encoding="utf-8-sig").splitlines()
    people: List[Person] = []
    i = 0
    while i < len(lines):
        if lines[i].startswith("pevt "):
            person, i = parse_pevt(lines, i)
            people.append(person)
        else:
            i += 1
    people_by_name: Dict[str, List[Person]] = {}
    for person in people:
        people_by_name.setdefault(gw_name_key(person), []).append(person)

    def enrich(person: Optional[Person]) -> None:
        if person is None:
            return
        candidates = people_by_name.get(gw_name_key(person), [])
        if person.occurrence is not None:
            candidates = [p for p in candidates if p.occurrence == person.occurrence]
        if len(candidates) == 1:
            merge_events(person, candidates[0].events)
            person.source = person.source or candidates[0].source

    families: List[Family] = []
    i = 0
    while i < len(lines):
        if lines[i].startswith("fam "):
            family, i = parse_family(lines, i, people_by_name)
            enrich(family.father)
            enrich(family.mother)
            if family.marriage:
                for parent in (family.father, family.mother):
                    if parent:
                        merge_events(parent, [family.marriage])
            for child in family.children:
                enrich(child)
            families.append(family)
        else:
            i += 1
    return GeneWebData(people, families)


def load_database(path: Path) -> Tuple[List[Person], set, set]:
    uri = path.resolve().as_uri() + "?mode=ro"
    conn = sqlite3.connect(uri, uri=True)
    conn.row_factory = sqlite3.Row
    try:
        people: List[Person] = []
        events: Dict[int, List[Event]] = {}
        for event in conn.execute("SELECT person_id, kind, date, place FROM events ORDER BY id"):
            events.setdefault(event["person_id"], []).append(Event(event["kind"], event["date"], event["place"]))
        for row in conn.execute("SELECT * FROM persons ORDER BY id"):
            person = Person(
                row["full_name"], row["given_names"] or "", row["surname"] or "",
                row["sex"], id=row["id"], gedcom_id=row["gedcom_id"],
            )
            person.events.extend(events.get(row["id"], []))
            people.append(person)
        parents = {(r[0], r[1]) for r in conn.execute("SELECT person_a, person_b FROM relations WHERE kind='parent'")}
        spouses = {tuple(sorted((r[0], r[1]))) for r in conn.execute("SELECT person_a, person_b FROM relations WHERE kind='époux'")}
        return people, parents, spouses
    finally:
        conn.close()


def match_person(person: Person, db_by_name: Dict[str, List[Person]]) -> Match:
    candidates = db_by_name.get(name_key(person), [])
    ids = [p.id for p in candidates if p.id is not None]
    if not candidates:
        return Match("unmatched", candidate_ids=ids)
    viable: List[Tuple[Person, List[str]]] = []
    for candidate in candidates:
        basis = ["nom"]
        conflict = False
        for external in person.events:
            internal = [e for e in candidate.events if e.kind == external.kind]
            if not internal:
                continue
            external_year = year_of(external.date)
            external_place = normalize_place(external.place)
            if external_year and not any(year_of(e.date) == external_year for e in internal):
                conflict = True
            for event in internal:
                if external_year and year_of(event.date) == external_year:
                    basis.append("%s:%s" % (external.kind, external_year))
                if external_place and normalize_place(event.place) == external_place:
                    basis.append("%s-lieu:%s" % (external.kind, external_place))
        if not conflict:
            viable.append((candidate, list(dict.fromkeys(basis))))
    if len(viable) == 1 and len(viable[0][1]) > 1:
        return Match("matched", viable[0][0], viable[0][1], ids)
    if len(viable) == 1:
        return Match("insufficient", viable[0][0], viable[0][1], ids)
    if viable:
        return Match("ambiguous", candidate_ids=ids)
    return Match("conflict", candidate_ids=ids)


def compare(data: GeneWebData, db_people: List[Person], parent_links: set, spouse_links: set) -> Dict[str, object]:
    db_by_name: Dict[str, List[Person]] = {}
    for person in db_people:
        db_by_name.setdefault(name_key(person), []).append(person)
    counts = {key: 0 for key in ("matched", "unmatched", "ambiguous", "insufficient", "conflict")}
    candidates: Dict[Tuple[str, int, int], Dict[str, object]] = {}
    skipped: List[Dict[str, object]] = []
    already_keys: set = set()

    def match(person: Optional[Person], role: str, family: str) -> Optional[Match]:
        if person is None:
            return None
        result = match_person(person, db_by_name)
        counts[result.status] += 1
        if result.status != "matched":
            skipped.append({"status": result.status, "role": role, "name": person.full_name,
                            "candidate_ids": result.candidate_ids, "family": family})
        return result

    for family in data.families:
        father = match(family.father, "conjoint 1", family.header)
        mother = match(family.mother, "conjoint 2", family.header)
        parents = [m for m in (father, mother) if m and m.status == "matched" and m.person]
        for child in family.children:
            child_match = match(child, "enfant", family.header)
            if not child_match or child_match.status != "matched" or not child_match.person:
                continue
            for parent_match in parents:
                parent = parent_match.person
                child_person = child_match.person
                assert parent is not None and child_person is not None and parent.id is not None and child_person.id is not None
                if parent.id == child_person.id:
                    counts["conflict"] += 1
                    continue
                key = ("parent", parent.id, child_person.id)
                if (parent.id, child_person.id) in parent_links:
                    already_keys.add(key)
                    continue
                source = child.source or family.source or "Export GeneWeb local"
                candidates[key] = {
                    "kind": "parent", "person_a": parent.id, "person_b": child_person.id,
                    "parent_name": parent.full_name, "child_name": child_person.full_name,
                    "basis": sorted(set(parent_match.basis + child_match.basis)),
                    "source": source, "certainty": "B", "family": family.header,
                }
        if len(parents) == 2:
            a, b = parents[0].person, parents[1].person
            assert a is not None and b is not None and a.id is not None and b.id is not None
            pair = tuple(sorted((a.id, b.id)))
            if a.id == b.id:
                counts["conflict"] += 1
                continue
            if pair in spouse_links:
                already_keys.add(("époux", pair[0], pair[1]))
            else:
                key = ("époux", pair[0], pair[1])
                candidates[key] = {
                    "kind": "époux", "person_a": pair[0], "person_b": pair[1],
                    "parent_name": a.full_name, "child_name": b.full_name,
                    "basis": sorted(set(parents[0].basis + parents[1].basis)),
                    "source": family.source or "Export GeneWeb local", "certainty": "B", "family": family.header,
                }
    return {
        "families": len(data.families), "counts": counts, "already_present": len(already_keys),
        "candidates": list(candidates.values()), "skipped": skipped,
    }


def print_report(report: Dict[str, object], limit: int, details: bool) -> None:
    counts = report["counts"]
    candidates = report["candidates"]
    print(tr("cmp.summary", families=report["families"], candidates=len(candidates),
               ambiguous=counts["ambiguous"], unmatched=counts["unmatched"],
               insufficient=counts["insufficient"], conflict=counts["conflict"], already=report["already_present"]))
    print(tr("cmp.privacy"))
    if not candidates:
        print(tr("cmp.none"))
    for candidate in candidates[:limit]:
        if candidate["kind"] == "parent":
            print(tr("cmp.parent", parent=candidate["parent_name"], parent_id=candidate["person_a"],
                     child=candidate["child_name"], child_id=candidate["person_b"],
                     basis=", ".join(candidate["basis"]), source=candidate["source"]))
        else:
            print(tr("cmp.spouse", a=candidate["parent_name"], aid=candidate["person_a"],
                     b=candidate["child_name"], bid=candidate["person_b"],
                     basis=", ".join(candidate["basis"]), source=candidate["source"]))
    if len(candidates) > limit:
        print(tr("cmp.more", n=len(candidates) - limit))
    if details:
        skipped = report.get("skipped", [])
        print(tr("cmp.details", n=sum(counts[k] for k in ("ambiguous", "unmatched", "insufficient", "conflict"))))
        for item in skipped[:limit]:
            print(tr("cmp.skipped", status=item["status"], role=item["role"], name=item["name"],
                     ids=", ".join(str(i) for i in item["candidate_ids"]) or "-"))
        if len(skipped) > limit:
            print(tr("cmp.more", n=len(skipped) - limit))


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = i18n.init(list(sys.argv[1:] if argv is None else argv))
    if not args or args[0] in ("-h", "--help"):
        print(tr("cmp.help"))
        return 0 if args else 2
    limit = 50
    details = False
    json_path: Optional[Path] = None
    positional: List[str] = []
    i = 0
    while i < len(args):
        arg = args[i]
        if arg == "--limite" and i + 1 < len(args):
            try:
                limit = max(1, int(args[i + 1]))
            except ValueError:
                print(tr("cmp.bad_limit"), file=sys.stderr)
                return 2
            i += 2
        elif arg == "--details":
            details = True
            i += 1
        elif arg == "--json" and i + 1 < len(args):
            json_path = Path(args[i + 1])
            i += 2
        else:
            positional.append(arg)
            i += 1
    if len(positional) != 2:
        print(tr("cmp.help"), file=sys.stderr)
        return 2
    try:
        data = parse_geneweb(Path(positional[1]))
        db_people, parent_links, spouse_links = load_database(Path(positional[0]))
        report = compare(data, db_people, parent_links, spouse_links)
        print_report(report, limit, details)
        if json_path:
            json_path.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
            print(tr("cmp.json", path=str(json_path)))
        return 0
    except (OSError, sqlite3.Error, UnicodeError) as error:
        print(tr("cmp.error", error=str(error)), file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
