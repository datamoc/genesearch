#!/usr/bin/env python3
"""Compare Annesso GEDCOM/GeneWeb exports without modifying them or arbre.db.

Subcommands inventory the exports, match identities conservatively, compare all
person/family properties with a read-only SQLite snapshot, and run synthetic
self-tests. Reports go only to explicit local paths. No network, import, merge,
schema migration or database write is performed.
"""
from __future__ import annotations

import argparse
from collections import Counter, defaultdict
import hashlib
import json
from pathlib import Path
import re
import sqlite3
import sys
import unicodedata
from zipfile import ZipFile

SCRIPTS = Path(__file__).resolve().parents[1] / "recherche-genealogique" / "scripts"
sys.path.insert(0, str(SCRIPTS))

import gedcom_import as ged  # noqa: E402
import geneanet_maj as gm  # noqa: E402

GED_MEMBER = "annesso_2026-12-23.ged"
GW_MEMBER = "annesso_2026-12-23.gw"


def read_member(path: Path, member: str) -> str:
    with ZipFile(path) as archive:
        return archive.read(member).decode("utf-8-sig")


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def tag_paths(nodes, prefix=""):
    counts = Counter()
    for node in nodes:
        path = f'{prefix}.{node["tag"]}' if prefix else node["tag"]
        counts[path] += 1
        counts.update(tag_paths(node["children"], path))
    return counts


def counter_dict(counter):
    return dict(sorted(counter.items()))


def raw_gw_tag_inventory(text):
    contexts = defaultdict(Counter)
    context = "top"
    for line in text.split("\n"):
        stripped = line.strip()
        if stripped.startswith("notes "):
            context = "notes"
            continue
        if stripped == "end notes":
            context = "top"
            continue
        if stripped.startswith("pevt "):
            context = "pevt"
            continue
        if stripped == "end pevt":
            context = "top"
            continue
        if stripped.startswith("fam "):
            context = "fam"
        if stripped == "fevt":
            context = "fevt"
            continue
        if stripped == "end fevt":
            context = "fam"
            continue
        if stripped == "beg":
            context = "children"
            continue
        if stripped == "end" and context == "children":
            context = "fam"
            continue
        if stripped.startswith("rel "):
            context = "rel"
            continue
        if stripped == "end" and context == "rel":
            context = "top"
            continue
        if re.match(r"(notes-db|page-ext|wizard-note)", stripped):
            context = "raw-block"
            continue
        if stripped.startswith("end ") and context == "raw-block":
            context = "top"
            continue
        if not stripped and context in ("top", "fam"):
            context = "top"
            continue
        for token in stripped.split():
            if token.startswith("#"):
                tag = token[1:].split(":", 1)[0]
                contexts[tag][context] += 1
    return {
        "by_tag": {tag: counter_dict(counts) for tag, counts in sorted(contexts.items())},
        "total": sum(sum(counts.values()) for counts in contexts.values()),
        "noment_total": sum(contexts.get("noment", {}).values()),
    }


def raw_ged_tag_counts(text):
    counts = Counter()
    pattern = re.compile(r"^\s*(\d+)\s+(@[^@]+@\s+)?(\w+)\s?(.*)$")
    for line in text.splitlines():
        match = pattern.match(line)
        if match:
            counts[match.group(3)] += 1
    return counts


def walk_nodes(nodes):
    for node in nodes:
        yield node
        yield from walk_nodes(node["children"])


def ged_marker_values(records):
    return {
        tag: counter_dict(Counter(
            node["value"] for node in walk_nodes(records)
            if node["tag"] == tag and node["value"]
        ))
        for tag in ("DEAT", "MARR", "BIRT", "ADOP", "EVEN", "DIV")
    }


def inventory(ged_path: Path, gw_path: Path):
    ged_text = read_member(ged_path, GED_MEMBER)
    gw_text = read_member(gw_path, GW_MEMBER).replace("\r\n", "\n")
    records = ged.parse_records(ged_text)
    tree = gm.read_gw(gw_text)
    rewritten = gm.write_gw(tree)
    roundtrip = {
        "equal": rewritten == gw_text,
        "source_lines": len(gw_text.split("\n")),
        "rewritten_lines": len(rewritten.split("\n")),
    }
    if rewritten != gw_text:
        for index, (left, right) in enumerate(
            zip(gw_text.split("\n"), rewritten.split("\n")), 1
        ):
            if left != right:
                roundtrip["first_difference_line"] = index
                roundtrip["source_line_length"] = len(left)
                roundtrip["rewritten_line_length"] = len(right)
                break

    ged_paths = tag_paths(records)
    gw_families = tree.families()
    result = {
        "ged": {
            "path": str(ged_path),
            "sha256": sha256(ged_path),
            "top_level": counter_dict(Counter(node["tag"] for node in records)),
            "distinct_paths": len(ged_paths),
            "paths": counter_dict(ged_paths),
            "raw_tag_counts_including_conc_cont": counter_dict(raw_ged_tag_counts(ged_text)),
            "marker_values": ged_marker_values(records),
            "indi_xrefs": len({node["xref"] for node in records if node["tag"] == "INDI"}),
        },
        "gw": {
            "path": str(gw_path),
            "sha256": sha256(gw_path),
            "persons": len(tree.persons),
            "persons_with_occurrence": sum(1 for person in tree.persons.values() if person.occ),
            "relation_block_line_kinds": counter_dict(Counter(
                line.split()[0] for kind, block in tree.blocks if kind == "rel" for line in block[1]
            )),
            "families": len(gw_families),
            "children": sum(len(family.children) for family in gw_families),
            "access": counter_dict(gm.access_counts(tree)),
            "blocks": counter_dict(Counter(kind for kind, _ in tree.blocks)),
            "info_keys": counter_dict(
                Counter(key for person in tree.persons.values() for key in person.info)
            ),
            "non_date_codes_by_info_key": {
                key: counter_dict(Counter(
                    person.info[key] for person in tree.persons.values()
                    if key in person.info and date_code(person.info[key])
                ))
                for key in ("birth", "bapt", "death", "buri")
            },
            "head_tags": counter_dict(
                Counter(
                    token
                    for person in tree.persons.values()
                    for token in person.head
                    if token.startswith("#")
                )
            ),
            "event_tags": counter_dict(
                Counter(
                    event[0].split()[0]
                    for person in tree.persons.values()
                    for event in person.events
                )
            ),
            "family_event_tags": counter_dict(
                Counter(
                    event[0].split()[0]
                    for family in gw_families
                    for event in family.events
                )
            ),
            "family_line_kinds": counter_dict(
                Counter(line.split()[0] for family in gw_families for line in family.lines)
            ),
            "raw_tag_inventory": raw_gw_tag_inventory(gw_text),
            "roundtrip": roundtrip,
        },
    }
    result["structural_deltas"] = {
        "ged_indi_minus_gw_persons": result["ged"]["indi_xrefs"] - len(tree.persons),
        "gw_families_minus_ged_fam": len(gw_families)
        - result["ged"]["top_level"].get("FAM", 0),
        "gw_children_minus_ged_chil": result["gw"]["children"]
        - ged_paths.get("FAM.CHIL", 0),
        "ged_fams_minus_husb_wife": ged_paths.get("INDI.FAMS", 0)
        - ged_paths.get("FAM.HUSB", 0)
        - ged_paths.get("FAM.WIFE", 0),
    }
    return result


def values(node, tag):
    return [child["value"] for child in node["children"] if child["tag"] == tag]


def structure_diagnostics(records, tree):
    """Explain export structural deltas using identifiers, never identity fusion."""
    indi = {node["xref"]: node for node in records if node["tag"] == "INDI"}
    families = {node["xref"]: node for node in records if node["tag"] == "FAM"}
    fams_links = [
        (xref, target)
        for xref, node in indi.items()
        for target in values(node, "FAMS")
    ]
    fams_counts = Counter(fams_links)
    missing_fams_targets = sorted({target for _, target in fams_links if target not in families})
    missing_backlinks = []
    for xref, target in fams_links:
        family = families.get(target)
        if family is not None and xref not in values(family, "HUSB") + values(family, "WIFE"):
            missing_backlinks.append({"indi": xref, "fam": target})
    missing_forward_links = []
    for xref, family in families.items():
        for role in ("HUSB", "WIFE"):
            for target in values(family, role):
                if target in indi and xref not in values(indi[target], "FAMS"):
                    missing_forward_links.append({"indi": target, "fam": xref, "role": role})

    assigned = {person.ged_id for person in tree.persons.values() if person.ged_id}
    unassigned_roles = Counter(
        role
        for family in families.values()
        for role in ("HUSB", "WIFE", "CHIL")
        for target in values(family, role)
        if target not in assigned
    )
    ged_child_links = Counter(
        target for family in families.values() for target in values(family, "CHIL")
    )
    gw_child_links = Counter(
        child.ged_id for family in tree.families() for child in family.children if child.ged_id
    )
    unmapped_gw_children = sum(
        1 for family in tree.families() for child in family.children if not child.ged_id
    )

    def ged_signature(family):
        members = frozenset(values(family, "HUSB") + values(family, "WIFE"))
        children = tuple(sorted(values(family, "CHIL")))
        return members, children

    def gw_signature(family):
        members = frozenset(person.ged_id for person in family.members if person and person.ged_id)
        children = tuple(sorted(child.ged_id for child in family.children if child.ged_id))
        return members, children

    ged_by_signature = {}
    for xref, family in families.items():
        ged_by_signature.setdefault(ged_signature(family), []).append(xref)
    gw_by_signature = {}
    for index, family in enumerate(tree.families()):
        gw_by_signature.setdefault(gw_signature(family), []).append(index)
    shared_signatures = set(ged_by_signature) & set(gw_by_signature)
    unmatched_gw_families = [
        index
        for signature, indexes in gw_by_signature.items()
        if signature not in ged_by_signature
        for index in indexes
    ]
    unmatched_ged_families = [
        xref
        for signature, xrefs in ged_by_signature.items()
        if signature not in gw_by_signature
        for xref in xrefs
    ]
    ged_by_members = {}
    for xref, family in families.items():
        ged_by_members.setdefault(ged_signature(family)[0], []).append(xref)
    gw_family_details = []
    for index in unmatched_gw_families:
        family = tree.families()[index]
        members, children = gw_signature(family)
        gw_family_details.append({
            "index": index,
            "members": sorted(members),
            "children": list(children),
            "ged_families_with_same_members": ged_by_members.get(members, []),
        })
    ged_family_details = []
    for xref in unmatched_ged_families:
        members, children = ged_signature(families[xref])
        ged_family_details.append({
            "xref": xref,
            "members": sorted(members),
            "children": list(children),
            "contains_unassigned_person": any(
                target not in assigned for target in tuple(members) + tuple(children)
            ),
        })
    return {
        "unassigned_person_roles": counter_dict(unassigned_roles),
        "fams_links": {
            "count": len(fams_links),
            "duplicate_indi_fams_targets": {
                f"{xref} {target}": count
                for (xref, target), count in sorted(fams_counts.items())
                if count > 1
            },
            "targets_missing_fam_record": missing_fams_targets,
            "fams_without_husb_wife_backlink": missing_backlinks,
            "husb_wife_without_fams_backlink": missing_forward_links,
        },
        "children": {
            "ged_links": sum(ged_child_links.values()),
            "gw_links_mapped": sum(gw_child_links.values()),
            "gw_links_unmapped": unmapped_gw_children,
            "ged_only_by_xref": {
                xref: count
                for xref, count in sorted((ged_child_links - gw_child_links).items())
            },
            "gw_only_by_xref": {
                xref: count
                for xref, count in sorted((gw_child_links - ged_child_links).items())
            },
            "ged_child_xrefs_unassigned_to_gw": sorted(
                xref for xref in ged_child_links if xref not in assigned
            ),
        },
        "families": {
            "ged": len(families),
            "gw": len(tree.families()),
            "shared_exact_mapped_signatures": len(shared_signatures),
            "ged_signature_multiplicity": {
                str(signature): len(xrefs)
                for signature, xrefs in ged_by_signature.items()
                if len(xrefs) > 1
            },
            "gw_signature_multiplicity": {
                str(signature): len(indexes)
                for signature, indexes in gw_by_signature.items()
                if len(indexes) > 1
            },
            "unmatched_gw_family_indexes": unmatched_gw_families,
            "unmatched_ged_family_xrefs": unmatched_ged_families,
            "unmatched_gw_family_details": gw_family_details,
            "unmatched_ged_family_details": ged_family_details,
            "unmatched_ged_families_with_unassigned_person": [
                xref
                for xref in unmatched_ged_families
                if any(
                    target not in assigned
                    for target in values(families[xref], "HUSB")
                    + values(families[xref], "WIFE")
                    + values(families[xref], "CHIL")
                )
            ],
        },
    }


def match_exports(ged_path: Path, gw_path: Path):
    records = ged.parse_records(read_member(ged_path, GED_MEMBER))
    tree = gm.read_gw(read_member(gw_path, GW_MEMBER).replace("\r\n", "\n"))
    unmatched_ged = gm.match_exports(tree, records)
    matched = [person for person in tree.persons.values() if person.ged_id]
    unmatched_gw = [person for person in tree.persons.values() if not person.ged_id]
    ged_xrefs = {node["xref"] for node in records if node["tag"] == "INDI"}
    assigned_xrefs = [person.ged_id for person in matched]
    assigned_counts = Counter(assigned_xrefs)
    empty_name_xrefs = []
    for node in records:
        if node["tag"] != "INDI":
            continue
        name = (ged.child(node, "NAME") or {"value": ""})["value"]
        if not gm.name_key(name):
            empty_name_xrefs.append(node["xref"])
    return {
        "ged": {"path": str(ged_path), "sha256": sha256(ged_path)},
        "gw": {"path": str(gw_path), "sha256": sha256(gw_path)},
        "counts": {
            "gw_persons": len(tree.persons),
            "gw_matched_to_ged": len(matched),
            "gw_unmatched": len(unmatched_gw),
            "ged_unmatched_reported_by_matcher": len(unmatched_ged),
            "ged_xrefs": len(ged_xrefs),
            "ged_xrefs_assigned": len(set(assigned_xrefs)),
            "ged_xrefs_unassigned": len(ged_xrefs - set(assigned_xrefs)),
            "ged_xrefs_assigned_more_than_once": sum(
                1 for count in assigned_counts.values() if count > 1
            ),
            "ged_indi_with_empty_normalized_name": len(empty_name_xrefs),
            "matched_with_occurrence": sum(1 for person in matched if person.occ),
        },
        "matched_access": counter_dict(Counter(person.access or "-" for person in matched)),
        "unmatched_gw_access": counter_dict(
            Counter(person.access or "-" for person in unmatched_gw)
        ),
        "unmatched_ged_xrefs_reported_by_matcher": sorted(unmatched_ged),
        "unassigned_ged_xrefs": sorted(ged_xrefs - set(assigned_xrefs)),
        "empty_normalized_name_ged_xrefs": sorted(empty_name_xrefs),
        "duplicate_ged_xref_assignments": {
            xref: count for xref, count in sorted(assigned_counts.items()) if count > 1
        },
        "structure": structure_diagnostics(records, tree),
        "unmatched_gw_keys": [
            {"key": person.ref(), "access": person.access or "-"}
            for person in unmatched_gw
        ],
        "method_limit": (
            "Appariement heuristique par noms, dates et liens familiaux ; "
            "une correspondance n'est pas une preuve d'identité et ne fusionne rien."
        ),
    }


def open_db_read_only(path: Path):
    connection = sqlite3.connect(
        f"file:{path.resolve().as_posix()}?mode=ro", uri=True
    )
    connection.row_factory = sqlite3.Row
    connection.execute("PRAGMA query_only = ON")
    return connection


def db_schema(path: Path):
    before = sha256(path)
    connection = open_db_read_only(path)
    try:
        tables = [
            dict(row)
            for row in connection.execute(
                "SELECT name, sql FROM sqlite_master WHERE type='table' ORDER BY name"
            )
        ]
        counts = {}
        for table in tables:
            name = table["name"].replace('"', '""')
            counts[table["name"]] = connection.execute(
                f'SELECT COUNT(*) FROM "{name}"'
            ).fetchone()[0]
    finally:
        connection.close()
    after = sha256(path)
    return {
        "path": str(path),
        "sha256_before": before,
        "sha256_after": after,
        "unchanged": before == after,
        "tables": tables,
        "counts": counts,
        "access": "SQLite mode=ro + PRAGMA query_only=ON; aucune écriture",
    }


EVENT_KINDS = {
    "BIRT": "naissance", "BAPM": "baptême", "CHR": "baptême",
    "DEAT": "décès", "BURI": "inhumation", "CENS": "recensement",
    "OCCU": "profession", "RESI": "résidence", "EMIG": "émigration",
    "IMMI": "immigration", "ADOP": "adoption", "MARR": "mariage",
    "DIV": "divorce", "PACS": "pacs", "EVEN": "événement",
}
KIND_ALIASES = {
    "birt": "naissance", "birth": "naissance", "naissance": "naissance",
    "bapm": "baptême", "bapt": "baptême", "chr": "baptême", "bapteme": "baptême",
    "deat": "décès", "death": "décès", "deces": "décès",
    "buri": "inhumation", "inhumation": "inhumation",
    "cens": "recensement", "recensement": "recensement",
    "occu": "profession", "occupation": "profession", "profession": "profession",
    "resi": "résidence", "residence": "résidence",
    "emig": "émigration", "emigration": "émigration",
    "immi": "immigration", "immigration": "immigration",
    "adop": "adoption", "adoption": "adoption",
    "marr": "mariage", "mariage": "mariage",
    "div": "divorce", "divorce": "divorce",
    "pacs": "pacs", "even": "événement", "evenement": "événement",
    "epoux": "conjoint", "epouse": "conjoint", "spouse": "conjoint",
    "conjoint": "conjoint", "conjointe": "conjoint", "union": "conjoint",
    "parent": "parent", "enfant": "enfant", "child": "enfant",
}


def normalize_text(value):
    text = unicodedata.normalize("NFKD", str(value or ""))
    text = "".join(char for char in text if not unicodedata.combining(char))
    return " ".join(re.sub(r"[^a-z0-9]+", " ", text.casefold()).split())


def normalize_name(value):
    return gm.name_key(str(value or "").replace("_", " "))


GW_NON_DATE_CODES = {"od", "?", "mj", "nd", "0"}
GW_DATE_CODE_MEANINGS = {
    "od": "deceased_date_unknown",
    "0": "geneweb_placeholder_not_a_date",
    "?": "unknown_geneweb_code",
    "mj": "unknown_geneweb_code",
    "nd": "unknown_geneweb_code",
}


def date_code(value):
    raw = " ".join(str(value or "").split()).casefold()
    return raw if raw in GW_NON_DATE_CODES else None


def normalize_date(value):
    raw = " ".join(str(value or "").split())
    if not raw or date_code(raw):
        return ""
    converted = gm.gw_date(raw)
    return normalize_text(converted if converted is not None else raw)


def normalize_place(value):
    return normalize_text(str(value or "").replace("_", " "))


def year_of(value):
    match = re.search(r"(?<!\d)(\d{4})(?!\d)", str(value or ""))
    return int(match.group(1)) if match else None


def normalize_kind(value):
    key = normalize_text(value).replace(" ", "")
    return KIND_ALIASES.get(key, key)


def row_value(row, key, default=None):
    return row[key] if key in row.keys() else default


def load_database(path: Path):
    connection = open_db_read_only(path)
    try:
        persons = {
            row["id"]: dict(row)
            for row in connection.execute("SELECT * FROM persons ORDER BY id")
        }
        events = [dict(row) for row in connection.execute("SELECT * FROM events ORDER BY id")]
        relations = [dict(row) for row in connection.execute("SELECT * FROM relations ORDER BY id")]
        evidence = [dict(row) for row in connection.execute("SELECT * FROM evidence ORDER BY id")]
        sources = {
            row["id"]: dict(row)
            for row in connection.execute("SELECT * FROM sources ORDER BY id")
        }
    finally:
        connection.close()
    events_by_person = defaultdict(list)
    for event in events:
        events_by_person[event["person_id"]].append(event)
    relations_by_person = defaultdict(list)
    relation_keys = defaultdict(list)
    for relation in relations:
        a, b, kind = relation["person_a"], relation["person_b"], normalize_kind(relation["kind"])
        relations_by_person[a].append(relation)
        relations_by_person[b].append(relation)
        if kind == "parent":
            key = ("parent", a, b)
        elif kind in ("époux", "epouse", "conjoint", "conjointe", "spouse", "union"):
            key = ("conjoint",) + tuple(sorted((a, b)))
        else:
            key = (kind, a, b)
        relation_keys[key].append(relation)
    evidence_by_event = defaultdict(list)
    evidence_by_relation = defaultdict(list)
    unlinked_evidence = []
    for item in evidence:
        if item.get("event_id"):
            evidence_by_event[item["event_id"]].append(item)
        elif item.get("relation_id"):
            evidence_by_relation[item["relation_id"]].append(item)
        else:
            unlinked_evidence.append(item)
    return {
        "persons": persons, "events": events, "relations": relations,
        "evidence": evidence, "sources": sources,
        "events_by_person": events_by_person, "relations_by_person": relations_by_person,
        "relation_keys": relation_keys, "evidence_by_event": evidence_by_event,
        "evidence_by_relation": evidence_by_relation, "unlinked_evidence": unlinked_evidence,
    }


def ged_name(node):
    raw = (ged.child(node, "NAME") or {"value": ""})["value"]
    match = re.match(r"^(.*?)\s*/([^/]*)/\s*(.*)$", raw)
    if match:
        given = match.group(1).strip()
        surname = match.group(2).strip()
        suffix = match.group(3).strip()
    else:
        given, surname, suffix = raw.strip(), "", ""
    full = " ".join(part for part in (given, surname, suffix) if part)
    return {"raw": raw, "given": given, "surname": surname, "suffix": suffix, "full": full}


def ged_event_kind(node):
    kind = EVENT_KINDS.get(node["tag"])
    if node["tag"] == "EVEN" and kind:
        type_node = ged.child(node, "TYPE")
        type_key = normalize_text(type_node["value"] if type_node else "").replace(" ", "")
        kind = {
            "pacs": "pacs", "div": "divorce", "divorce": "divorce",
            "marr": "mariage", "marriage": "mariage", "mariage": "mariage",
        }.get(type_key, kind)
    return kind


def ged_events(node):
    result = []
    for child in node["children"]:
        kind = ged_event_kind(child)
        if not kind:
            continue
        notes = values(child, "NOTE")
        result.append({
            "kind": kind, "tag": child["tag"], "node": child,
            "type_raw": (ged.child(child, "TYPE") or {"value": None})["value"],
            "date": (ged.child(child, "DATE") or {"value": None})["value"],
            "place": (ged.child(child, "PLAC") or {"value": None})["value"],
            "details": child["value"] or "\n".join(notes) or None,
            "notes": notes,
        })
    return result


def ged_relation_views(records):
    """Return directed parent and undirected spouse candidate links by GED xref."""
    result = defaultdict(list)
    for family in (node for node in records if node["tag"] == "FAM"):
        husb, wife = values(family, "HUSB"), values(family, "WIFE")
        children = values(family, "CHIL")
        spouses = husb + wife
        for index, left in enumerate(spouses):
            for right in spouses[index + 1:]:
                result[left].append(("conjoint", right, family["xref"]))
                result[right].append(("conjoint", left, family["xref"]))
        for parent in spouses:
            for child in children:
                result[parent].append(("parent", child, family["xref"]))
                result[child].append(("enfant", parent, family["xref"]))
    return result


def database_name_keys(person):
    given = row_value(person, "given_names", "") or ""
    surname = row_value(person, "surname", "") or ""
    full = row_value(person, "full_name", "") or ""
    return {
        key for key in (
            normalize_name(full), normalize_name(f"{given} {surname}"),
            normalize_name(f"{surname} {given}"),
        ) if key
    }


def local_relation_exists(db, kind, left_id, right_id):
    if kind == "conjoint":
        key = ("conjoint",) + tuple(sorted((left_id, right_id)))
    elif kind == "parent":
        key = ("parent", left_id, right_id)
    elif kind == "enfant":
        key = ("parent", right_id, left_id)
    else:
        key = (normalize_kind(kind), left_id, right_id)
    return bool(db["relation_keys"].get(key))


def fallback_basis(view, candidate_id, db, relation_views, direct_db_by_xref):
    """Compatibility indices for a homonym candidate; name is not an index."""
    indices = set()
    conflicts = []
    local_events = db["events_by_person"].get(candidate_id, [])
    for external in view["events"]:
        kind = normalize_kind(external["kind"])
        same_kind = [e for e in local_events if normalize_kind(e["kind"]) == kind]
        compatible = False
        for local in same_kind:
            external_date, local_date = normalize_date(external.get("date")), normalize_date(local.get("date"))
            external_place = normalize_place(external.get("place"))
            local_place = normalize_place(local.get("place"))
            if external_date and external_date == local_date:
                compatible = True
            if external_place and external_place == local_place:
                compatible = True
            if kind in ("naissance", "décès"):
                external_year, local_year = year_of(external.get("date")), year_of(local.get("date"))
                if external_year and local_year and external_year != local_year:
                    conflicts.append(f"{kind}: années {external_year} != {local_year}")
        if compatible:
            indices.add("événement:" + kind)
    for kind, other_xref, _family in relation_views.get(view["xref"], []):
        other_id = direct_db_by_xref.get(other_xref)
        if other_id and local_relation_exists(db, kind, candidate_id, other_id):
            indices.add("relation:" + normalize_kind(kind))
    return indices, sorted(set(conflicts))


def match_ged_to_database(records, db):
    nodes = [node for node in records if node["tag"] == "INDI"]
    by_gedcom = defaultdict(list)
    name_index = defaultdict(list)
    for person_id, person in db["persons"].items():
        gedcom_id = (row_value(person, "gedcom_id", "") or "").strip()
        if gedcom_id:
            by_gedcom[gedcom_id].append(person_id)
        for key in database_name_keys(person):
            name_index[key].append(person_id)
    relation_views = ged_relation_views(records)
    assignments = {}
    pending = []
    for node in nodes:
        xref = node["xref"]
        name = ged_name(node)
        view = {"xref": xref, "name": name, "events": ged_events(node)}
        ids = sorted(set(by_gedcom.get(xref, [])))
        if len(ids) == 1:
            assignments[xref] = {
                "status": "matched", "db_id": ids[0], "basis": ["gedcom_id"],
                "candidate_ids": ids, "conflicts": [], "view": view,
            }
        elif len(ids) > 1:
            assignments[xref] = {
                "status": "ambiguous", "db_id": None, "basis": ["gedcom_id dupliqué"],
                "candidate_ids": ids, "conflicts": [], "view": view,
            }
        else:
            pending.append((node, view))
    direct_db_by_xref = {
        xref: item["db_id"] for xref, item in assignments.items() if item["db_id"] is not None
    }
    used_db = defaultdict(list)
    for xref, person_id in direct_db_by_xref.items():
        used_db[person_id].append(xref)
    for person_id, xrefs in used_db.items():
        if len(xrefs) > 1:
            for xref in xrefs:
                assignments[xref].update({
                    "status": "ambiguous", "db_id": None,
                    "basis": ["plusieurs xrefs vers le même id local"],
                    "conflicts": ["attribution locale non unique"],
                })
                direct_db_by_xref.pop(xref, None)
    unavailable_db = set(used_db)
    for node, view in pending:
        xref = node["xref"]
        key = normalize_name(view["name"]["full"] or view["name"]["raw"])
        candidate_ids = sorted(set(name_index.get(key, [])))
        if not key:
            assignments[xref] = {
                "status": "insufficient", "db_id": None, "basis": ["nom normalisé vide"],
                "candidate_ids": candidate_ids, "conflicts": [], "view": view,
            }
            continue
        if not candidate_ids:
            assignments[xref] = {
                "status": "unmatched", "db_id": None, "basis": ["aucun homonyme local"],
                "candidate_ids": [], "conflicts": [], "view": view,
            }
            continue
        viable = []
        conflicts_by_id = {}
        for candidate_id in candidate_ids:
            if candidate_id in unavailable_db:
                continue
            indices, conflicts = fallback_basis(view, candidate_id, db, relation_views, direct_db_by_xref)
            conflicts_by_id[candidate_id] = conflicts
            if not conflicts and len(indices) >= 2:
                viable.append((candidate_id, sorted(indices)))
        if len(viable) == 1:
            candidate_id, basis = viable[0]
            assignments[xref] = {
                "status": "matched", "db_id": candidate_id,
                "basis": ["nom + " + " + ".join(basis)], "candidate_ids": candidate_ids,
                "conflicts": [], "view": view,
            }
            direct_db_by_xref[xref] = candidate_id
            unavailable_db.add(candidate_id)
        elif len(viable) > 1:
            assignments[xref] = {
                "status": "ambiguous", "db_id": None, "basis": ["homonymes avec indices compatibles"],
                "candidate_ids": [item[0] for item in viable], "conflicts": [], "view": view,
            }
        elif any(conflicts_by_id.values()):
            assignments[xref] = {
                "status": "conflict", "db_id": None, "basis": ["conflit de dates de naissance/décès"],
                "candidate_ids": candidate_ids,
                "conflicts": sorted({c for values_ in conflicts_by_id.values() for c in values_}),
                "view": view,
            }
        else:
            assignments[xref] = {
                "status": "insufficient", "db_id": None,
                "basis": ["nom seul ou moins de deux indices compatibles"],
                "candidate_ids": candidate_ids, "conflicts": [], "view": view,
            }
    return assignments, relation_views


def match_gw_through_ged(tree, ged_assignments):
    result = {}
    for key, person in tree.persons.items():
        ged = ged_assignments.get(person.ged_id)
        if not ged:
            result[key] = {
                "status": "unmatched", "db_id": None, "gedcom_id": person.ged_id,
                "basis": ["aucun xref GEDCOM attribué"], "candidate_ids": [], "conflicts": [],
            }
        else:
            result[key] = {
                "status": ged["status"], "db_id": ged["db_id"], "gedcom_id": person.ged_id,
                "basis": ["via appariement GEDCOM/GW heuristique"] + ged["basis"],
                "candidate_ids": ged["candidate_ids"], "conflicts": ged["conflicts"],
            }
    return result


def value_status(raw, local, normalizer=normalize_text):
    if raw is None or raw == "":
        return "empty_export"
    if local is None or local == "":
        return "missing_local"
    if str(raw) == str(local):
        return "exact"
    if normalizer(raw) == normalizer(local):
        return "normalized"
    return "different"


def date_value_status(raw, local):
    if raw is not None and raw != "" and str(raw) == str(local):
        return "exact"
    if date_code(raw) or date_code(local):
        return "code_geneweb_non_date"
    return value_status(raw, local, normalize_date)


def note_status(raw, local):
    if raw is None or raw == "":
        return "empty_export"
    if local is None or local == "":
        return "missing_local"
    if str(raw) == str(local):
        return "exact"
    left, right = normalize_text(raw), normalize_text(local)
    if left and right and (left in right or right in left):
        return "normalized"
    return "different"


def overall_status(statuses):
    statuses = set(statuses)
    for status in (
        "different", "no_local_relation", "missing_local", "ambiguous", "insufficient",
        "not_comparable", "no_field_compared", "code_geneweb_non_date", "partial_local",
    ):
        if status in statuses:
            return status
    if "normalized" in statuses:
        return "normalized"
    if "exact" in statuses:
        return "exact"
    return "empty_export"


def add_property(records, path, raw, local=None, status=None, normalizer=normalize_text, **extra):
    item = {
        "path": path, "raw": raw, "local": local,
        "status": status or value_status(raw, local, normalizer),
    }
    item.update(extra)
    records.append(item)
    return item


def add_unmapped_node(records, node, path):
    add_property(records, path, node.get("value"), None, "unmapped")
    for child in node["children"]:
        add_unmapped_node(records, child, path + "." + child["tag"])


def add_metadata_node(records, node, path):
    add_property(records, path, node.get("value"), None, "metadata")
    for child in node["children"]:
        add_metadata_node(records, child, path + "." + child["tag"])


def source_text(source):
    if not source:
        return ""
    return " ; ".join(
        str(source.get(key) or "") for key in ("label", "reference", "url", "local_file")
        if source.get(key)
    )


def evidence_texts(items, db):
    texts = []
    for item in items:
        source = db["sources"].get(item.get("source_id"))
        texts.append(source_text(source))
        if item.get("notes"):
            texts.append(item["notes"])
    return [text for text in texts if text]


def citation_status(raw, items, db):
    if raw is None or raw == "":
        return "empty_export"
    texts = evidence_texts(items, db)
    if not texts:
        return "missing_local"
    if any(str(raw) == text for text in texts):
        return "exact"
    key = normalize_text(raw)
    if key and any(key in normalize_text(text) or normalize_text(text) in key for text in texts):
        return "normalized"
    return "different"


def media_values(items, db):
    values = []
    for item in items:
        source = db["sources"].get(item.get("source_id"))
        if source:
            values.extend(source.get(key) for key in ("local_file", "url") if source.get(key))
    return values


def media_status(raw, values):
    if raw is None or raw == "":
        return "empty_export"
    if not values:
        return "missing_local"
    if any(str(raw) == str(value) for value in values):
        return "exact"
    key = normalize_text(raw)
    if key and any(key in normalize_text(value) or normalize_text(value) in key for value in values):
        return "normalized"
    return "different"


def person_evidence(db, person_id):
    person = db["persons"].get(person_id, {})
    result = []
    for event in db["events_by_person"].get(person_id, []):
        result.extend(db["evidence_by_event"].get(event["id"], []))
    for relation in db["relations_by_person"].get(person_id, []):
        result.extend(db["evidence_by_relation"].get(relation["id"], []))
    name = normalize_name(row_value(person, "full_name", ""))
    if name:
        for item in db["unlinked_evidence"]:
            if name in normalize_name(item.get("claim", "")):
                result.append(item)
    return result


def local_private_signal(db, person_id):
    person = db["persons"].get(person_id)
    if not person:
        return False
    notes = row_value(person, "notes", "") or ""
    normalized = unicodedata.normalize("NFKD", notes).casefold()
    normalized = "".join(char for char in normalized if not unicodedata.combining(char))
    private_access = re.search(r"(?<![a-z0-9])#apriv(?![a-z0-9])", normalized)
    if normalized.lstrip().startswith("[prive") or private_access:
        return True
    return any(
        normalize_kind(event["kind"]) == "naissance"
        and (year_of(event.get("date")) or 0) >= 1900
        for event in db["events_by_person"].get(person_id, [])
    )


def event_score(external, local):
    score = 0
    external_date, local_date = normalize_date(external.get("date")), normalize_date(local.get("date"))
    external_place = normalize_place(external.get("place"))
    local_place = normalize_place(local.get("place"))
    if external_date and external_date == local_date:
        score += 4
    if external_place and external_place == local_place:
        score += 4
    if normalize_text(external.get("details")) and normalize_text(external.get("details")) == normalize_text(local.get("details")):
        score += 1
    return score


def has_event_fields(external):
    return any(external.get(key) not in (None, "") for key in ("date", "place", "details", "source"))


def match_local_event(external, local_events, used_ids):
    same_kind = [
        event for event in local_events
        if normalize_kind(event["kind"]) == normalize_kind(external["kind"])
    ]
    if date_code(external.get("date")) == "0" and not any(
        external.get(key) not in (None, "") for key in ("place", "details", "source")
    ):
        return None, "not_comparable"
    if not has_event_fields(external):
        candidates = [event for event in same_kind if event["id"] not in used_ids]
        if not candidates and len(same_kind) == 1:
            external["_reused_local_event"] = True
            return same_kind[0], "no_field_compared"
        if not candidates:
            return None, "missing_local" if not same_kind else "ambiguous"
        if len(candidates) == 1:
            return candidates[0], "no_field_compared"
        equivalent = {
            (
                normalize_date(event.get("date")), normalize_place(event.get("place")),
                normalize_text(event.get("details")),
            )
            for event in candidates
        }
        if len(equivalent) == 1:
            return candidates[0], "no_field_compared"
        return None, "ambiguous"
    candidates = [event for event in same_kind if event["id"] not in used_ids]
    reused = False
    if not candidates:
        candidates = same_kind
        reused = True
    if not candidates:
        return None, "missing_local"
    if date_code(external.get("date")):
        empty_date = [event for event in candidates if not normalize_date(event.get("date"))]
        if empty_date:
            candidates = empty_date
    scored = sorted(((event_score(external, event), event) for event in candidates), key=lambda item: item[0], reverse=True)
    best_score = scored[0][0]
    best = [event for score, event in scored if score == best_score]
    if len(best) > 1:
        equivalent = {
            (
                normalize_kind(event["kind"]), normalize_date(event.get("date")),
                normalize_place(event.get("place")), normalize_text(event.get("details")),
            )
            for event in best
        }
        if len(equivalent) != 1:
            return None, "ambiguous"
    if reused:
        event = best[0]
        if best_score <= 0 and not date_code(external.get("date")) and not external.get("source"):
            return None, "missing_local"
        for field, normalizer in (("date", normalize_date), ("place", normalize_place)):
            external_value = external.get(field)
            local_value = event.get(field)
            if field == "date" and date_code(external_value):
                continue
            if external_value and local_value and normalizer(external_value) != normalizer(local_value):
                return None, "missing_local"
        external["_reused_local_event"] = True
    return best[0], None


def event_value_status(external, local):
    statuses = []
    if external.get("date"):
        code = date_code(external["date"])
        if code == "od" and normalize_kind(external["kind"]) == "décès":
            # od signifie ici « décédé, date inconnue » : compatible avec une
            # date locale vide ou plus précise, sans prétendre à une égalité brute.
            statuses.append("normalized")
        elif code:
            statuses.append("not_comparable")
        else:
            statuses.append(date_value_status(external["date"], local.get("date")))
    if external.get("place"):
        statuses.append(value_status(external["place"], local.get("place"), normalize_place))
    if external.get("details"):
        statuses.append(note_status(external["details"], local.get("details")))
    if not statuses:
        return "no_field_compared"
    if "different" in statuses:
        return "different"
    if "missing_local" in statuses:
        return "partial_local"
    return overall_status(statuses)


def compare_event_node(records, node, path, external, local_event, event_status, db, used_ids):
    local_summary = None
    if local_event:
        local_summary = {key: local_event.get(key) for key in ("id", "kind", "date", "place", "details")}
        used_ids.add(local_event["id"])
        if event_status is None:
            event_status = event_value_status(external, local_event)
    raw_event = {
        "date": external.get("date"), "place": external.get("place"),
        "details": external.get("details"), "source": external.get("source"),
    }
    if external.get("lines"):
        raw_event["lines"] = external["lines"]
    extra = {"local_event_found": bool(local_event)}
    if external.get("_reused_local_event"):
        extra["reused_local_event"] = True
    if external.get("union_status"):
        extra["union_status"] = external["union_status"]
        if event_status == "unmapped":
            extra["reason"] = "attributs d'union sans table locale dédiée ; pas de matching avec un événement générique"
    add_property(records, path, raw_event, local_summary, event_status or "not_comparable", **extra)
    local_items = db["evidence_by_event"].get(local_event["id"], []) if local_event else []
    note_parts = [str(item.get("notes") or "") for item in local_items]
    if local_event and local_event.get("details"):
        # details est une représentation locale possible des notes dans les
        # imports existants ; on le cherche pour tous les chemins, pas seulement GW info.
        note_parts.insert(0, str(local_event.get("details") or ""))
    local_notes = "\n".join(note_parts) if local_event else None
    for child in node["children"]:
        child_path = path + "." + child["tag"]
        if child["tag"] == "DATE":
            code = date_code(child["value"])
            extra = {"date_code": code, "date_code_meaning": GW_DATE_CODE_MEANINGS.get(code)} if code else {}
            add_property(records, child_path, child["value"], local_event.get("date") if local_event else None,
                         date_value_status(child["value"], local_event.get("date") if local_event else None)
                         if code or local_event else "not_comparable",
                         normalize_date, **extra)
        elif child["tag"] == "PLAC":
            add_property(records, child_path, child["value"], local_event.get("place") if local_event else None,
                         "not_comparable" if not local_event else None, normalize_place)
        elif child["tag"] == "NOTE":
            add_property(records, child_path, child["value"], local_notes,
                         "not_comparable" if not local_event else note_status(child["value"], local_notes),
                         local_note_representation="events.details + evidence.notes")
        elif child["tag"] == "SOUR":
            add_property(records, child_path, child["value"], evidence_texts(local_items, db),
                         "not_comparable" if not local_event else citation_status(child["value"], local_items, db))
        elif child["tag"] == "TYPE" and node.get("tag") == "EVEN":
            add_property(records, child_path, child["value"], local_event.get("kind") if local_event else None,
                         "not_comparable" if not local_event else "represented_elsewhere",
                         role="event_type_mapped_to_kind")
        elif child["tag"] in ("FAMC", "FAMS"):
            add_property(records, child_path, child["value"], None, "unmapped",
                         reason="lien familial à comparer dans les relations")
        else:
            add_unmapped_node(records, child, child_path)


def compare_relation_link(records, path, raw_target, family_xref, xref, kind, assignments, relation_views, db):
    relevant = [item for item in relation_views.get(xref, []) if item[2] == family_xref and item[0] == kind]
    if not relevant:
        add_property(records, path, raw_target, None, "unmapped", reason="lien non résolu dans l'export")
        return
    local_ids = []
    statuses = []
    for link_kind, other_xref, _ in relevant:
        left = assignments.get(xref, {}).get("db_id")
        right = assignments.get(other_xref, {}).get("db_id")
        if not left or not right:
            statuses.append("insufficient")
            continue
        matches = []
        for relation in db["relations_by_person"].get(left, []):
            a, b = relation["person_a"], relation["person_b"]
            if normalize_kind(relation["kind"]) == "parent" and link_kind == "parent" and (a, b) == (left, right):
                matches.append(relation)
            elif normalize_kind(relation["kind"]) == "parent" and link_kind == "enfant" and (a, b) == (right, left):
                matches.append(relation)
            elif normalize_kind(relation["kind"]) == "conjoint" and link_kind == "conjoint" and {a, b} == {left, right}:
                matches.append(relation)
        local_ids.extend(relation["id"] for relation in matches)
        statuses.append("exact" if matches else "missing_local")
    add_property(records, path, raw_target, local_ids, overall_status(statuses) if statuses else "insufficient")


def compare_ged_person(node, assignment, assignments, relation_views, db):
    records = []
    used_event_ids = set()
    person_id = assignment.get("db_id")
    local = db["persons"].get(person_id) if person_id else None
    comparable = bool(local)
    name = ged_name(node)
    if comparable:
        local_name = row_value(local, "full_name", "")
        add_property(records, "INDI.NAME", name["raw"], local_name,
                     value_status(name["full"] or name["raw"], local_name, normalize_name),
                     given=name["given"], surname=name["surname"])
        add_property(records, "INDI.SEX", (ged.child(node, "SEX") or {"value": None})["value"],
                     row_value(local, "sex"), normalizer=normalize_text)
    else:
        add_property(records, "INDI.NAME", name["raw"], None, "not_comparable")
        add_property(records, "INDI.SEX", (ged.child(node, "SEX") or {"value": None})["value"],
                     None, "not_comparable")
    for child in node["children"]:
        path = "INDI." + child["tag"]
        tag = child["tag"]
        if tag in ("NAME", "SEX"):
            if tag == "NAME":
                for part in child["children"]:
                    add_unmapped_node(records, part, path + "." + part["tag"])
            continue
        if tag == "NOTE":
            local_notes = row_value(local, "notes") if local else None
            add_property(records, path, child["value"], local_notes,
                         "not_comparable" if not local else note_status(child["value"], local_notes))
        elif tag == "SOUR":
            items = person_evidence(db, person_id) if local else []
            add_property(records, path, child["value"], evidence_texts(items, db),
                         "not_comparable" if not local else citation_status(child["value"], items, db))
            for part in child["children"]:
                add_unmapped_node(records, part, path + "." + part["tag"])
        elif tag == "OBJE":
            add_property(records, path, child["value"], None, "unmapped",
                         reason="conteneur média ; FILE est comparé séparément")
            for part in child["children"]:
                if part["tag"] == "FILE":
                    items = person_evidence(db, person_id) if local else []
                    local_files = media_values(items, db)
                    match_status = "not_comparable" if not local else media_status(part["value"], local_files)
                    add_property(records, path + ".FILE", part["value"], local_files, "not_comparable",
                                 local_representation="sources.local_file/url liés à la personne (partiel)",
                                 media_match_status=match_status)
                else:
                    add_unmapped_node(records, part, path + "." + part["tag"])
        elif tag in ("FAMC", "FAMS"):
            kind = "enfant" if tag == "FAMC" else "conjoint"
            compare_relation_link(records, path, child["value"], child["value"], node["xref"], kind,
                                  assignments, relation_views, db)
        elif tag in EVENT_KINDS:
            external = next(item for item in ged_events(node) if item["node"] is child)
            local_event = None
            event_status = "not_comparable"
            if local:
                local_event, event_status = match_local_event(
                    external, db["events_by_person"].get(person_id, []), used_event_ids
                )
            compare_event_node(records, child, path, external, local_event, event_status, db, used_event_ids)
        else:
            add_unmapped_node(records, child, path)
    return {"properties": records, "used_event_ids": sorted(used_event_ids)}


def find_local_relations(db, kind, left_id, right_id):
    result = []
    for relation in db["relations_by_person"].get(left_id, []):
        a, b = relation["person_a"], relation["person_b"]
        local_kind = normalize_kind(relation["kind"])
        if kind == "parent" and local_kind == "parent" and (a, b) == (left_id, right_id):
            result.append(relation)
        elif kind == "enfant" and local_kind == "parent" and (a, b) == (right_id, left_id):
            result.append(relation)
        elif kind == "conjoint" and local_kind == "conjoint" and {a, b} == {left_id, right_id}:
            result.append(relation)
    return result


def compare_ged_family(node, assignments, db):
    records = []
    used_relation_ids = set()
    used_event_ids = set()
    husb, wife, children = values(node, "HUSB"), values(node, "WIFE"), values(node, "CHIL")
    members = husb + wife
    member_ids = [assignments.get(xref, {}).get("db_id") for xref in members]
    for role, xrefs in (("HUSB", husb), ("WIFE", wife), ("CHIL", children)):
        for xref in xrefs:
            db_id = assignments.get(xref, {}).get("db_id")
            add_property(records, "FAM." + role, xref, db_id,
                         "exact" if db_id else "insufficient")
    if len(members) >= 2 and all(member_ids):
        for index, left in enumerate(members):
            for right_index in range(index + 1, len(members)):
                right = members[right_index]
                matches = find_local_relations(db, "conjoint", member_ids[index], member_ids[right_index])
                used_relation_ids.update(relation["id"] for relation in matches)
                add_property(records, "FAM._relation.conjoint", [left, right],
                             [relation["id"] for relation in matches],
                             "exact" if matches else "missing_local")
    else:
        add_property(records, "FAM._relation.conjoint", members, None, "insufficient")
    for child in children:
        child_id = assignments.get(child, {}).get("db_id")
        for parent, parent_id in zip(members, member_ids):
            if not child_id or not parent_id:
                add_property(records, "FAM.CHIL._relation.parent", [parent, child], None, "insufficient")
                continue
            matches = find_local_relations(db, "parent", parent_id, child_id)
            used_relation_ids.update(relation["id"] for relation in matches)
            add_property(records, "FAM.CHIL._relation.parent", [parent, child],
                         [relation["id"] for relation in matches],
                         "exact" if matches else "missing_local")
    relation_items = []
    for relation_id in used_relation_ids:
        relation_items.extend(db["evidence_by_relation"].get(relation_id, []))
    local_family_notes = "\n".join(str(item.get("notes") or "") for item in relation_items)
    local_spouse_events = []
    for person_id in member_ids:
        if person_id:
            local_spouse_events.extend(db["events_by_person"].get(person_id, []))
    for child in node["children"]:
        path = "FAM." + child["tag"]
        tag = child["tag"]
        if tag in ("HUSB", "WIFE", "CHIL"):
            continue
        if tag in EVENT_KINDS:
            external = next(item for item in ged_events(node) if item["node"] is child)
            local_event = None
            event_status = "not_comparable"
            if local_spouse_events:
                local_event, event_status = match_local_event(external, local_spouse_events, used_event_ids)
            compare_event_node(records, child, path, external, local_event, event_status, db, used_event_ids)
        elif tag == "NOTE":
            add_property(records, path, child["value"], local_family_notes,
                         note_status(child["value"], local_family_notes) if relation_items else "no_local_relation")
        elif tag == "SOUR":
            add_property(records, path, child["value"], evidence_texts(relation_items, db),
                         citation_status(child["value"], relation_items, db) if relation_items else "no_local_relation")
            for part in child["children"]:
                add_unmapped_node(records, part, path + "." + part["tag"])
        else:
            add_unmapped_node(records, child, path)
    return {
        "properties": records, "used_relation_ids": sorted(used_relation_ids),
        "used_event_ids": sorted(used_event_ids),
    }


def property_summary(records):
    def summarize(items):
        by_path = defaultdict(Counter)
        for item in items:
            by_path[item["path"]][item["status"]] += 1
        return {
            "total": len(items),
            "by_status": counter_dict(Counter(item["status"] for item in items)),
            "by_path": {
                path: {"total": sum(counts.values()), "statuses": counter_dict(counts)}
                for path, counts in sorted(by_path.items())
            },
        }
    deduplicated = [
        item for item in records
        if not item.get("duplicate_representation") and not item.get("derived_representation")
    ]
    result = summarize(records)
    result.update({
        "deduplicated_total": len(deduplicated),
        "deduplicated_by_status": counter_dict(Counter(item["status"] for item in deduplicated)),
        "deduplicated_by_path": summarize(deduplicated)["by_path"],
        "duplicate_representation_count": sum(1 for item in records if item.get("duplicate_representation")),
        "derived_representation_count": sum(1 for item in records if item.get("derived_representation")),
    })
    return result


def compact_property_summary(summary):
    return {
        key: summary[key]
        for key in (
            "total", "by_status", "deduplicated_total", "deduplicated_by_status",
            "duplicate_representation_count", "derived_representation_count",
        )
    }


def compare_ged_export(records, db, assignments, relation_views):
    people = []
    all_properties = []
    used_event_ids = set()
    for node in (node for node in records if node["tag"] == "INDI"):
        assignment = assignments[node["xref"]]
        comparison = compare_ged_person(node, assignment, assignments, relation_views, db)
        used_event_ids.update(comparison["used_event_ids"])
        all_properties.extend(comparison["properties"])
        people.append({
            "xref": node["xref"], "status": assignment["status"], "db_id": assignment["db_id"],
            "basis": assignment["basis"], "candidate_ids": assignment["candidate_ids"],
            "conflicts": assignment["conflicts"], "properties": comparison["properties"],
            "property_summary": compact_property_summary(property_summary(comparison["properties"])),
        })
    families = []
    used_relation_ids = set()
    for node in (node for node in records if node["tag"] == "FAM"):
        comparison = compare_ged_family(node, assignments, db)
        used_relation_ids.update(comparison["used_relation_ids"])
        used_event_ids.update(comparison["used_event_ids"])
        all_properties.extend(comparison["properties"])
        families.append({
            "xref": node["xref"], "properties": comparison["properties"],
            "property_summary": compact_property_summary(property_summary(comparison["properties"])),
        })
    metadata = []
    for node in (node for node in records if node["tag"] not in ("INDI", "FAM")):
        add_metadata_node(metadata, node, node["tag"])
    all_properties.extend(metadata)
    return {
        "people": people, "families": families, "metadata": metadata,
        "property_summary": property_summary(all_properties),
        "used_event_ids": sorted(used_event_ids), "used_relation_ids": sorted(used_relation_ids),
    }


def public_assignment(xref, item):
    return {
        "xref": xref,
        "status": item["status"],
        "db_id": item["db_id"],
        "basis": item["basis"],
        "candidate_ids": item["candidate_ids"],
        "conflicts": item["conflicts"],
    }


def gw_tag(token):
    return token[1:].split(":", 1)[0] if token.startswith("#") else token.split(":", 1)[0]


def gw_value(token):
    return gm.decode(token or "")


def gw_tag_value(lines, tags):
    wanted = set(tags)
    for line in lines:
        tokens = line.split()
        for index, token in enumerate(tokens[:-1]):
            if token.startswith("#") and gw_tag(token) in wanted:
                return gw_value(tokens[index + 1])
    return None


def gw_event(lines, path):
    first = lines[0].split()
    tag = gw_tag(first[0])
    kind = EVENT_KINDS.get(tag.upper()) or KIND_ALIASES.get(normalize_text(tag), normalize_text(tag))
    date_parts = []
    for token in first[1:]:
        if token.startswith("#"):
            break
        date_parts.append(token)
    notes = [
        gw_value(line.split(" ", 1)[1] if " " in line else "")
        for line in lines[1:] if line.startswith(("note ", "comm "))
    ]
    return {
        "kind": kind, "tag": tag, "path": path, "lines": lines,
        "date": gw_value(" ".join(date_parts)) or None,
        "place": gw_tag_value(lines, ("p", "bp", "pp", "dp", "rp", "mp", "mn")),
        "source": gw_tag_value(lines, ("s", "src", "bs", "ps", "ds", "rs", "ms")),
        "details": "\n".join(note for note in notes if note) or None,
    }


def gw_known_event(external):
    tag = external.get("tag", "")
    return tag.upper() in EVENT_KINDS or normalize_text(tag) in KIND_ALIASES


def gw_info_events(person):
    info = person.info
    specs = (
        ("naissance", "birth", ("birth", "bp", "bn", "bs"), "bp", "bs", "bn"),
        ("baptême", "bapt", ("bapt", "pp", "pn", "ps"), "pp", "ps", "pn"),
        ("décès", "death", ("death", "dp", "dn", "ds"), "dp", "ds", "dn"),
        ("inhumation", "buri", ("buri", "buri_kind", "rp", "rn", "rs"), "rp", "rs", "rn"),
    )
    result = []
    for kind, date_key, keys, place_key, source_key, detail_key in specs:
        if not any(key in info for key in keys):
            continue
        result.append({
            "kind": kind, "tag": date_key, "path": "GW.event.info." + date_key,
            "date": gw_value(info.get(date_key)) if date_key in info else None,
            "place": gw_value(info.get(place_key)) if place_key in info else None,
            "source": gw_value(info.get(source_key)) if source_key in info else None,
            "details": gw_value(info.get(detail_key)) if detail_key in info else None,
            "lines": [], "note_uses_details": True,
        })
    if "occu" in info:
        result.append({
            "kind": "profession", "tag": "occu", "path": "GW.event.info.occu",
            "date": None, "place": None, "source": None,
            "details": gw_value(info["occu"]), "lines": [], "note_uses_details": True,
        })
    return result


def compare_gw_event(records, external, local_event, event_status, db, used_ids):
    path = external["path"]
    start = len(records)
    synthetic = {"children": []}
    if external.get("date") is not None:
        synthetic["children"].append({"tag": "DATE", "value": external["date"], "children": []})
    if external.get("place") is not None:
        synthetic["children"].append({"tag": "PLAC", "value": external["place"], "children": []})
    if external.get("details") is not None:
        synthetic["children"].append({"tag": "NOTE", "value": external["details"], "children": []})
    if external.get("source") is not None:
        synthetic["children"].append({"tag": "SOUR", "value": external["source"], "children": []})
    compare_event_node(records, synthetic, path, external, local_event, event_status, db, used_ids)
    known_tags = {"p", "bp", "pp", "dp", "rp", "mp", "mn", "s", "src", "bs", "ps", "ds", "rs", "ms", "note", "comm"}
    for line in external.get("lines", [])[1:]:
        tokens = line.split()
        if not tokens:
            continue
        tag = gw_tag(tokens[0])
        child_path = path + "." + tokens[0].lstrip("#")
        if tag in known_tags:
            add_property(records, child_path, line, None, "represented_elsewhere",
                         reason="valeur portée par le champ de l'événement comparé")
        else:
            add_property(records, child_path, line, None, "unmapped")
    if external.get("_duplicate_representation"):
        for item in records[start:]:
            item["duplicate_representation"] = True
            item["duplicate_of"] = external.get("_duplicate_of")


def local_events_of_kind(db, person_id, kind):
    return [
        event for event in db["events_by_person"].get(person_id, [])
        if normalize_kind(event["kind"]) == normalize_kind(kind)
    ]


def compare_gw_person(person, assignment, tree, db):
    records = []
    used_event_ids = set()
    person_id = assignment.get("db_id")
    local = db["persons"].get(person_id) if person_id else None
    comparable = bool(local)
    raw_name = person.label()
    add_property(records, "GW.person.name", raw_name,
                 row_value(local, "full_name") if local else None,
                 value_status(raw_name, row_value(local, "full_name"), normalize_name) if local else "not_comparable")
    add_property(records, "GW.person.occurrence", person.occ, None, "unmapped",
                 reason="aucune colonne occurrence dans persons")
    add_property(records, "GW.person.sex", person.sex,
                 row_value(local, "sex") if local else None,
                 value_status(person.sex, row_value(local, "sex"), normalize_text) if local else "not_comparable")
    add_property(records, "GW.person.access", person.access or "-", None, "unmapped",
                 reason="aucune colonne access dans persons",
                 local_private_signal=local_private_signal(db, person_id) if local else None)
    head = person.head
    index = 0
    while index < len(head):
        token = head[index]
        if not token.startswith("#"):
            add_property(records, "GW.head.raw", token, None, "unmapped")
            index += 1
            continue
        tag = gw_tag(token)
        value = head[index + 1] if index + 1 < len(head) else None
        path = "GW.head.#" + tag
        if tag in ("image", "photo"):
            items = person_evidence(db, person_id) if local else []
            local_files = media_values(items, db)
            match_status = "not_comparable" if not local else media_status(gw_value(value), local_files)
            add_property(records, path, gw_value(value), local_files, "not_comparable",
                         local_representation="sources.local_file/url liés à la personne (partiel)",
                         media_match_status=match_status)
        elif tag in ("noment", "nick", "alias", "salias"):
            local_note = row_value(local, "notes") if local else None
            add_property(records, path, gw_value(value), local_note,
                         "not_comparable" if not local else note_status(gw_value(value), local_note))
        else:
            add_property(records, path, gw_value(value), None, "unmapped")
        index += 2 if value is not None else 1
    info = person.info
    info_event_keys = {
        "birth", "bp", "bn", "bs", "bapt", "pp", "pn", "ps", "death", "dp", "dn", "ds",
        "buri", "buri_kind", "rp", "rn", "rs", "occu",
    }
    info_key_event = {
        "birth": "birth", "bp": "birth", "bn": "birth", "bs": "birth",
        "bapt": "bapt", "pp": "bapt", "pn": "bapt", "ps": "bapt",
        "death": "death", "dp": "death", "dn": "death", "ds": "death",
        "buri": "buri", "buri_kind": "buri", "rp": "buri", "rn": "buri", "rs": "buri",
        "occu": "occu",
    }
    info_events = gw_info_events(person)
    pevt_events = [
        gw_event(event, "GW.event.pevt.#" + gw_tag(event[0].split()[0]))
        for event in person.events
    ]
    event_matches = {}
    for external in info_events + [event for event in pevt_events if gw_known_event(event)]:
        related_info = [
            info_event for info_event in info_events
            if info_event is not external
            and normalize_kind(info_event["kind"]) == normalize_kind(external["kind"])
        ]
        if local and external in pevt_events and not has_event_fields(external) and len(related_info) == 1:
            local_event, previous_status = event_matches[id(related_info[0])]
            if local_event:
                event_status = "no_field_compared"
                external["_reused_local_event"] = True
            else:
                local_event, event_status = match_local_event(
                    external, db["events_by_person"].get(person_id, []), used_event_ids
                )
        elif local:
            local_event, event_status = match_local_event(
                external, db["events_by_person"].get(person_id, []), used_event_ids
            )
        else:
            local_event, event_status = None, "not_comparable"
        if local and local_event:
            # Réserver le résultat immédiatement : la passe suivante doit
            # voir les mêmes consommations que la passe de comparaison.
            used_event_ids.add(local_event["id"])
        event_matches[id(external)] = (local_event, event_status)
    seen_local_events = {}
    for external in info_events + [event for event in pevt_events if gw_known_event(event)]:
        local_event, _ = event_matches[id(external)]
        if local_event:
            if local_event["id"] in seen_local_events:
                external["_duplicate_representation"] = True
                external["_duplicate_of"] = seen_local_events[local_event["id"]]
            else:
                seen_local_events[local_event["id"]] = external["path"]
    info_matches_by_path = {
        external["path"]: event_matches[id(external)] for external in info_events
    }
    for key, value in sorted(info.items()):
        path = "GW.info." + key
        decoded = gw_value(value)
        if key == "src":
            items = person_evidence(db, person_id) if local else []
            add_property(records, path, decoded, evidence_texts(items, db),
                         "not_comparable" if not local else citation_status(decoded, items, db))
        elif key == "buri_kind":
            add_property(records, path, decoded, None, "unmapped",
                         reason="type d'inhumation/crémation sans colonne locale dédiée")
        elif key in info_event_keys:
            external_path = "GW.event.info." + info_key_event[key]
            local_event, match_status = info_matches_by_path.get(external_path, (None, "not_comparable"))
            local_value = None
            normalizer = normalize_text
            status = "not_comparable" if not local else (match_status or "missing_local")
            extra = {"derived_representation": True}
            if key in ("birth", "bapt", "death", "buri"):
                code = date_code(decoded)
                local_value = local_event.get("date") if local_event else None
                if code:
                    status = "not_comparable" if not local else "code_geneweb_non_date"
                    extra.update(date_code=code, date_code_meaning=GW_DATE_CODE_MEANINGS.get(code))
                elif local_event:
                    status = date_value_status(decoded, local_value)
            elif local_event:
                if key in ("bp", "pp", "dp", "rp"):
                    local_value = local_event.get("place")
                    normalizer = normalize_place
                    status = value_status(decoded, local_value, normalizer)
                elif key in ("bn", "pn", "dn", "rn", "occu"):
                    local_value = local_event.get("details")
                    status = note_status(decoded, local_value)
                elif key in ("bs", "ps", "ds", "rs"):
                    items = db["evidence_by_event"].get(local_event["id"], [])
                    local_value = evidence_texts(items, db)
                    status = citation_status(decoded, items, db)
            add_property(records, path, decoded, local_value, status, normalizer, **extra)
        else:
            add_property(records, path, decoded, None, "unmapped")
    for external in info_events + pevt_events:
        if not gw_known_event(external):
            add_property(records, external["path"], external["lines"], None, "unmapped",
                         reason="type d'événement GeneWeb inconnu")
            continue
        local_event, event_status = event_matches[id(external)]
        compare_gw_event(records, external, local_event, event_status, db, used_event_ids)
    for kind, block in tree.blocks:
        if kind == "notes" and block[0] is person:
            raw_note = "\n".join(block[1][:-1])
            local_note = row_value(local, "notes") if local else None
            add_property(records, "GW.notes", raw_note, local_note,
                         "not_comparable" if not local else note_status(raw_note, local_note))
        elif kind == "rel" and block[0] is person:
            for line in block[1]:
                line_kind = line.split()[0] if line.split() else "blank"
                add_property(records, "GW.rel." + line_kind, line, None, "unmapped",
                             reason="relation personnelle GeneWeb hors famille (adoption, parrainage, etc.)")
    return {"properties": records, "used_event_ids": sorted(used_event_ids)}


def gw_union_status(family):
    tokens = family.wedding
    status = "default_married"
    sex_check = None
    raw = "+"
    for index, token in enumerate(tokens):
        tag = gw_tag(token)
        if tag in ("noment", "nmen"):
            status, raw = "no_mention", token
        elif tag == "pacs":
            status, raw = "pacs", token
        elif tag == "sep":
            status, raw = "separation", token
        if tag in ("noment", "nmen", "pacs") and index + 1 < len(tokens):
            candidate = tokens[index + 1]
            if re.fullmatch(r"[mf?]{2}", candidate) and candidate != "??":
                sex_check = candidate
    return {"status": status, "sex_check": sex_check, "raw": raw, "tokens": tokens}


def gw_wedding_event(family):
    lines = [" ".join(family.wedding)]
    union = gw_union_status(family)
    date = next((gw_value(token[1:]) for token in family.wedding
                 if token.startswith("+") and len(token) > 1), None)
    kind = "pacs" if union["status"] == "pacs" else (
        "événement" if union["status"] in ("no_mention", "separation") else "mariage"
    )
    return {
        "kind": kind, "tag": "marr", "path": "GW.event.family.wedding", "lines": lines,
        "date": date or None,
        "place": gw_tag_value(lines, ("mp", "p")),
        "source": gw_tag_value(lines, ("ms", "s", "src")),
        "details": None, "union_status": union["status"],
    }


def compare_common_child_place(records, path, raw, child_relations, db):
    comparisons = []
    local_values = []
    for index, entry in enumerate(child_relations):
        child_id = entry["child_id"]
        local_place = None
        if not child_id:
            status = "insufficient"
        else:
            events = local_events_of_kind(db, child_id, "naissance")
            if not events:
                status = "missing_local"
            else:
                event = min(events, key=lambda item: normalize_place(item.get("place")) != normalize_place(raw))
                local_place = event.get("place")
                local_values.append(local_place)
                status = value_status(raw, local_place, normalize_place)
        comparisons.append({"child_index": index, "db_id": child_id, "status": status, "local_place": local_place})
    add_property(records, path, raw, local_values,
                 overall_status([item["status"] for item in comparisons]) if comparisons else "insufficient",
                 role="common_children_birth_place", children=comparisons)


def compare_common_child_source(records, path, raw, child_relations, db):
    comparisons = []
    local_values = []
    for index, entry in enumerate(child_relations):
        items = [
            evidence
            for relation in entry["matches"]
            for evidence in db["evidence_by_relation"].get(relation["id"], [])
        ]
        texts = evidence_texts(items, db)
        local_values.extend(texts)
        if not entry["child_id"]:
            status = "insufficient"
        elif not entry["matches"]:
            status = "no_local_relation"
        else:
            status = citation_status(raw, items, db) if items else "missing_local"
        comparisons.append({"child_index": index, "db_id": entry["child_id"], "status": status})
    add_property(records, path, raw, local_values,
                 overall_status([item["status"] for item in comparisons]) if comparisons else "insufficient",
                 role="common_children_source", children=comparisons)


def compare_gw_family(family, assignments, db):
    records = []
    used_relation_ids = set()
    used_event_ids = set()
    members = [person for person in family.members if person]
    member_ids = [assignments.get(person.key, {}).get("db_id") for person in members]
    side_ids = [assignments.get(person.key, {}).get("db_id") if person else None
                for person in family.members]
    for index, person in enumerate(family.members):
        add_property(records, f"GW.family.member[{index}]", person.ref() if person else family.bogus[index],
                     side_ids[index], "exact" if side_ids[index] else "insufficient")
    spouse_matches = []
    if len(members) >= 2 and all(member_ids):
        spouse_matches = find_local_relations(db, "conjoint", member_ids[0], member_ids[1])
        used_relation_ids.update(relation["id"] for relation in spouse_matches)
        add_property(records, "GW.family._relation.conjoint", [person.ref() for person in members],
                     [relation["id"] for relation in spouse_matches], "exact" if spouse_matches else "missing_local")
    else:
        add_property(records, "GW.family._relation.conjoint", [person.ref() for person in members], None, "insufficient")
    union = gw_union_status(family)
    local_union_kinds = [relation["kind"] for relation in spouse_matches]
    add_property(records, "GW.family.union_status", union["raw"], local_union_kinds,
                 "represented_elsewhere" if union["status"] == "default_married" else "unmapped",
                 geneweb_status=union["status"],
                 meaning="NoMention ne prouve ni un mariage ni l’absence de mariage" if union["status"] == "no_mention" else union["status"])
    if union["sex_check"]:
        add_property(records, "GW.family.union_sex_check", union["sex_check"], None, "unmapped",
                     reason="contrôle de sexes GeneWeb sans colonne locale dédiée")
    child_relations = []
    for child in family.children:
        child_id = assignments.get(child.key, {}).get("db_id")
        for parent, parent_id in zip(members, member_ids):
            matches = []
            if not child_id or not parent_id:
                add_property(records, "GW.family.child._relation.parent", [parent.ref(), child.ref()], None, "insufficient")
            else:
                matches = find_local_relations(db, "parent", parent_id, child_id)
                used_relation_ids.update(relation["id"] for relation in matches)
                add_property(records, "GW.family.child._relation.parent", [parent.ref(), child.ref()],
                             [relation["id"] for relation in matches], "exact" if matches else "missing_local")
            child_relations.append({
                "child": child, "child_id": child_id, "parent_id": parent_id, "matches": matches,
            })
    relation_items = []
    for relation_id in used_relation_ids:
        relation_items.extend(db["evidence_by_relation"].get(relation_id, []))
    local_spouse_events = []
    for person_id in member_ids:
        if person_id:
            local_spouse_events.extend(db["events_by_person"].get(person_id, []))
    wedding = gw_wedding_event(family)
    seen_family_events = {}
    if any(wedding.get(key) for key in ("date", "place", "source")):
        local_event = None
        event_status = "not_comparable"
        if union["status"] in ("no_mention", "separation"):
            event_status = "unmapped"
        elif local_spouse_events:
            local_event, event_status = match_local_event(wedding, local_spouse_events, used_event_ids)
        if local_event:
            seen_family_events[local_event["id"]] = wedding["path"]
        compare_gw_event(records, wedding, local_event, event_status, db, used_event_ids)
    else:
        add_property(records, "GW.family.wedding", family.wedding, None, "represented_elsewhere",
                     reason="union représentée par la relation ; pas de date/lieu/source dans le marqueur")
    for line in family.lines:
        tag = line.split()[0].split(":", 1)[0]
        path = "GW.family." + tag
        if tag == "src":
            raw = line.split(" ", 1)[1] if " " in line else ""
            add_property(records, path, gw_value(raw), evidence_texts(relation_items, db),
                         citation_status(gw_value(raw), relation_items, db) if relation_items else "no_local_relation",
                         role="family_source")
        elif tag == "csrc":
            raw = line.split(" ", 1)[1] if " " in line else ""
            compare_common_child_source(records, path, gw_value(raw), child_relations, db)
        elif tag == "cbp":
            raw = line.split(" ", 1)[1] if " " in line else ""
            compare_common_child_place(records, path, gw_value(raw), child_relations, db)
        elif tag == "comm":
            raw = line.split(" ", 1)[1] if " " in line else ""
            notes = "\n".join(str(item.get("notes") or "") for item in relation_items)
            add_property(records, path, gw_value(raw), notes,
                         note_status(gw_value(raw), notes) if relation_items else "no_local_relation",
                         role="family_comment")
        else:
            add_property(records, path, line, None, "unmapped",
                         reason="témoin ou ligne familiale sans représentation locale dédiée")
    for event_lines in family.events:
        external = gw_event(event_lines, "GW.event.family.fevt.#" + gw_tag(event_lines[0].split()[0]))
        if not gw_known_event(external):
            add_property(records, external["path"], external["lines"], None, "unmapped",
                         reason="type d'événement familial GeneWeb inconnu")
            continue
        local_event = None
        event_status = "not_comparable"
        if local_spouse_events and not has_event_fields(external) and len(seen_family_events) == 1:
            local_event_id = next(iter(seen_family_events))
            local_event = next(event for event in local_spouse_events if event["id"] == local_event_id)
            event_status = "no_field_compared"
            external["_reused_local_event"] = True
        elif local_spouse_events:
            local_event, event_status = match_local_event(external, local_spouse_events, used_event_ids)
        if local_event:
            if local_event["id"] in seen_family_events:
                external["_duplicate_representation"] = True
                external["_duplicate_of"] = seen_family_events[local_event["id"]]
            else:
                seen_family_events[local_event["id"]] = external["path"]
        compare_gw_event(records, external, local_event, event_status, db, used_event_ids)
    return {
        "properties": records, "used_relation_ids": sorted(used_relation_ids),
        "used_event_ids": sorted(used_event_ids),
    }


def compare_gw_export(tree, db, assignments):
    people = []
    all_properties = []
    used_event_ids = set()
    for index, (key, person) in enumerate(tree.persons.items()):
        assignment = assignments[key]
        comparison = compare_gw_person(person, assignment, tree, db)
        used_event_ids.update(comparison["used_event_ids"])
        all_properties.extend(comparison["properties"])
        people.append({
            "index": index, "gedcom_id": assignment.get("gedcom_id"),
            "status": assignment["status"], "db_id": assignment["db_id"],
            "basis": assignment["basis"], "candidate_ids": assignment["candidate_ids"],
            "conflicts": assignment["conflicts"], "properties": comparison["properties"],
            "property_summary": compact_property_summary(property_summary(comparison["properties"])),
        })
    families = []
    used_relation_ids = set()
    for index, family in enumerate(tree.families()):
        comparison = compare_gw_family(family, assignments, db)
        used_relation_ids.update(comparison["used_relation_ids"])
        used_event_ids.update(comparison["used_event_ids"])
        all_properties.extend(comparison["properties"])
        families.append({
            "index": index, "properties": comparison["properties"],
            "property_summary": compact_property_summary(property_summary(comparison["properties"])),
        })
    metadata = []
    for index, (kind, block) in enumerate(tree.blocks):
        if kind == "raw":
            if not block.strip():
                path, status, reason = "GW.raw.blank", "metadata", "ligne vide de séparation"
            elif block == "gwplus" or block.startswith("encoding:"):
                path, status, reason = "GW.raw.header", "metadata", "en-tête GeneWeb"
            else:
                path, status, reason = "GW.raw.unmapped", "unmapped", "bloc brut GeneWeb non interprété"
            add_property(metadata, path, block, None, status, reason=reason, block_index=index)
    all_properties.extend(metadata)
    return {
        "people": people, "families": families, "metadata": metadata,
        "property_summary": property_summary(all_properties),
        "used_event_ids": sorted(used_event_ids), "used_relation_ids": sorted(used_relation_ids),
    }


def access_report(tree, assignments, db):
    counts = Counter()
    representations = Counter()
    signal_by_access = defaultdict(Counter)
    exceptions = []
    for index, (key, person) in enumerate(tree.persons.items()):
        assignment = assignments[key]
        access = person.access or "-"
        person_id = assignment.get("db_id")
        signal = local_private_signal(db, person_id) if person_id else None
        counts[access] += 1
        signal_key = "not_comparable" if signal is None else ("private_signal" if signal else "no_private_signal")
        signal_by_access[access][signal_key] += 1
        if not person_id:
            representation = "not_comparable"
        elif access == "#apriv" and signal:
            representation = "private_signal_but_no_explicit_access_column"
        elif access == "#apriv":
            representation = "no_indirect_private_signal_detected"
        elif access == "#apubl" and signal:
            representation = "potential_conflict_public_export_vs_local_private_signal"
        elif access == "#apubl":
            representation = "explicit_public_flag_unmapped"
        elif signal:
            representation = "unflagged_but_local_private_signal"
        else:
            representation = "unflagged_export_no_local_access_column"
        representations[representation] += 1
        if representation in (
            "no_indirect_private_signal_detected",
            "potential_conflict_public_export_vs_local_private_signal",
        ):
            exceptions.append({
                "index": index, "gedcom_id": person.ged_id, "db_id": person_id,
                "access": access, "local_private_signal": signal,
                "representation": representation,
            })
    local_private_total = sum(local_private_signal(db, person_id) for person_id in db["persons"])
    return {
        "export_access_counts": counter_dict(counts),
        "local_representation_counts": counter_dict(representations),
        "local_private_signal_by_access": {
            access: counter_dict(values) for access, values in sorted(signal_by_access.items())
        },
        "local_private_signal_total_all_db_persons": local_private_total,
        "exceptions": exceptions,
        "local_schema": "persons.access absent ; le signal local est indirect (note [PRIVÉ], #apriv dans les notes ou naissance >= 1900)",
        "caution": "Un signal indirect ne prouve pas que le drapeau GeneWeb explicite a été conservé.",
    }


def coverage_report(db, ged_assignments, gw_assignments, ged_comparison, gw_comparison):
    ged_ids = {item["db_id"] for item in ged_assignments.values() if item["db_id"]}
    gw_ids = {item["db_id"] for item in gw_assignments.values() if item["db_id"]}
    result = {}
    for label, ids, comparison in (
        ("ged", ged_ids, ged_comparison), ("gw", gw_ids, gw_comparison),
    ):
        used_events = set(comparison["used_event_ids"])
        used_relations = set(comparison["used_relation_ids"])
        unused_events = [event for event in db["events"] if event["id"] not in used_events]
        unused_relations = [relation for relation in db["relations"] if relation["id"] not in used_relations]
        result[label] = {
            "matched_local_persons": len(ids),
            "local_persons_not_matched": len(set(db["persons"]) - ids),
            "local_persons_not_matched_ids": sorted(set(db["persons"]) - ids),
            "local_events_not_used": len(unused_events),
            "local_events_not_used_by_kind": counter_dict(Counter(event["kind"] for event in unused_events)),
            "local_events_not_used_ids": [event["id"] for event in unused_events],
            "local_relations_not_used": len(unused_relations),
            "local_relations_not_used_by_kind": counter_dict(Counter(relation["kind"] for relation in unused_relations)),
            "local_relations_not_used_ids": [relation["id"] for relation in unused_relations],
            "caution": "Non utilisé ne signifie pas à supprimer : cela inclut les ajouts locaux, doublons et représentations non appariées.",
        }
    return result


def compact_exception(item):
    result = {"path": item["path"], "status": item["status"]}
    for key in (
        "local_event_found", "reused_local_event", "media_match_status", "date_code",
        "date_code_meaning", "duplicate_of", "derived_representation",
        "duplicate_representation", "union_status",
    ):
        if key in item:
            result[key] = item[key]
    return result


def exception_items(comparison, record_type, records):
    result = []
    ignored = {"exact", "normalized", "metadata", "represented_elsewhere", "empty_export"}
    for record in records:
        for item in record["properties"]:
            if item["status"] in ignored:
                continue
            result.append({
                "record_type": record_type,
                "record": record.get("xref", record.get("index")),
                "db_id": record.get("db_id"),
                **compact_exception(item),
            })
    return result


def compact_comparison(comparison):
    people = []
    for record in comparison["people"]:
        people.append({
            key: value for key, value in record.items() if key != "properties"
        } | {"exceptions": [
            compact_exception(item)
            for item in record["properties"]
            if item["status"] not in {"exact", "normalized", "metadata", "represented_elsewhere", "empty_export"}
        ]})
    families = []
    for record in comparison["families"]:
        families.append({
            key: value for key, value in record.items() if key != "properties"
        } | {"exceptions": [
            compact_exception(item)
            for item in record["properties"]
            if item["status"] not in {"exact", "normalized", "metadata", "represented_elsewhere", "empty_export"}
        ]})
    return {
        "people": people, "families": families,
        "property_summary": comparison["property_summary"],
        "used_event_count": len(comparison["used_event_ids"]),
        "used_relation_count": len(comparison["used_relation_ids"]),
    }


def compare_all_databases(ged_path: Path, gw_path: Path, db_path: Path):
    before = sha256(db_path)
    records = ged.parse_records(read_member(ged_path, GED_MEMBER))
    tree = gm.read_gw(read_member(gw_path, GW_MEMBER).replace("\r\n", "\n"))
    unmatched_ged = gm.match_exports(tree, records)
    db = load_database(db_path)
    ged_assignments, relation_views = match_ged_to_database(records, db)
    gw_assignments = match_gw_through_ged(tree, ged_assignments)
    ged_comparison = compare_ged_export(records, db, ged_assignments, relation_views)
    gw_comparison = compare_gw_export(tree, db, gw_assignments)
    after = sha256(db_path)
    ged_exceptions = exception_items(ged_comparison, "person", ged_comparison["people"])
    ged_exceptions += exception_items(ged_comparison, "family", ged_comparison["families"])
    gw_exceptions = exception_items(gw_comparison, "person", gw_comparison["people"])
    gw_exceptions += exception_items(gw_comparison, "family", gw_comparison["families"])
    assigned_xrefs = [person.ged_id for person in tree.persons.values() if person.ged_id]
    ged_xrefs = {node["xref"] for node in records if node["tag"] == "INDI"}
    unassigned_xrefs = sorted(ged_xrefs - set(assigned_xrefs))
    empty_name_xrefs = []
    for node in records:
        if node["tag"] != "INDI":
            continue
        name = (ged.child(node, "NAME") or {"value": ""})["value"]
        if not gm.name_key(name):
            empty_name_xrefs.append(node["xref"])
    return {
        "scope": {
            "ged": str(ged_path), "gw": str(gw_path), "db": str(db_path),
            "read_only": True, "network": False, "import_or_merge": False,
        },
        "hashes": {
            "ged_sha256": sha256(ged_path), "gw_sha256": sha256(gw_path),
            "db_sha256_before": before, "db_sha256_after": after,
            "db_unchanged": before == after,
        },
        "inventory": inventory(ged_path, gw_path),
        "export_matching": {
            "gw_persons": len(tree.persons),
            "gw_with_ged_xref": len(assigned_xrefs),
            "unique_ged_xrefs_assigned": len(set(assigned_xrefs)),
            "ged_unmatched_reported_by_matcher": len(unmatched_ged),
            "ged_xrefs_unassigned": len(unassigned_xrefs),
            "ged_indi_with_empty_normalized_name": len(empty_name_xrefs),
            "unassigned_ged_xrefs": unassigned_xrefs,
            "empty_normalized_name_ged_xrefs": sorted(empty_name_xrefs),
            "structure": structure_diagnostics(records, tree),
            "limit": "Heuristique de rapprochement, jamais une preuve d'identité.",
        },
        "db_counts": {name: len(db[name]) for name in ("persons", "events", "relations", "evidence", "sources")},
        "ged": {
            "identity_counts": counter_dict(Counter(item["status"] for item in ged_assignments.values())),
            "assignments": [public_assignment(xref, item) for xref, item in sorted(ged_assignments.items())],
            "comparison": ged_comparison,
            "exceptions": ged_exceptions,
        },
        "gw": {
            "identity_counts": counter_dict(Counter(item["status"] for item in gw_assignments.values())),
            "comparison": gw_comparison,
            "exceptions": gw_exceptions,
        },
        "access": access_report(tree, gw_assignments, db),
        "coverage": coverage_report(db, ged_assignments, gw_assignments, ged_comparison, gw_comparison),
        "method_limit": (
            "Lecture seule. Les statuts décrivent des propriétés, pas des preuves généalogiques : "
            "exact/normalized/different/missing_local/unmapped, mais aussi code_geneweb_non_date, "
            "no_field_compared et no_local_relation. Les identités GW passent par une heuristique GEDCOM. "
            "Les totaux dédupliqués excluent les représentations marquées ; aucune correction, fusion, "
            "migration ou suppression n'est effectuée."
        ),
    }


def render_markdown(report):
    lines = [
        "# Comparaison des exports Annesso du 2026-12-23",
        "",
        "## Périmètre et garantie",
        "",
        "- Lecture seule des deux ZIP et de `arbre.db` ; aucun import, fusion, correctif ou migration.",
        "- Empreinte SQLite avant/après identique : **" + str(report["hashes"]["db_unchanged"]) + "**.",
        "- Les rapprochements GeneWeb → GEDCOM → base sont heuristiques et ne prouvent pas l'identité.",
        "- Cette synthèse ne reproduit ni noms, ni notes, ni sources de personnes privées. Les JSON détaillés sont sensibles et ne doivent pas être partagés.",
        "",
        "## Inventaire structurel",
        "",
        "| Mesure | Valeur |", "|---|---:|",
    ]
    inv = report["inventory"]
    rows = (
        ("GEDCOM INDI", inv["ged"]["indi_xrefs"]),
        ("GEDCOM FAM", inv["ged"]["top_level"].get("FAM", 0)),
        ("GEDCOM chemins distincts", inv["ged"]["distinct_paths"]),
        ("GeneWeb personnes", inv["gw"]["persons"]),
        ("GeneWeb familles", inv["gw"]["families"]),
        ("GeneWeb enfants", inv["gw"]["children"]),
        ("GeneWeb round-trip identique", inv["gw"]["roundtrip"]["equal"]),
    )
    lines += [f"| {label} | {value} |" for label, value in rows]
    code_counts = inv["gw"]["non_date_codes_by_info_key"]
    code_parts = [
        f"`{key}={code}` {count}"
        for key, values in code_counts.items()
        for code, count in values.items()
    ]
    lines.append("")
    if code_parts:
        lines.append("Codes GeneWeb non-date relevés : " + ", ".join(code_parts) + ". Ils ne sont pas traités comme des dates.")
    lines += ["", "### Écarts structurels expliqués", ""]
    for key, value in inv["structural_deltas"].items():
        lines.append(f"- `{key}` : **{value}**.")
    matching = report["export_matching"]
    structure = matching["structure"]
    lines.append("")
    if (
        matching["ged_xrefs_unassigned"] == matching["ged_indi_with_empty_normalized_name"]
        and matching["unassigned_ged_xrefs"] == matching["empty_normalized_name_ged_xrefs"]
    ):
        lines.append(
            f"- Les **{matching['ged_xrefs_unassigned']}** INDI non assignés sont exactement ceux dont le nom normalisé est vide ; rôles dans les familles : `{structure['unassigned_person_roles']}`."
        )
    else:
        lines.append(
            f"- INDI non assignés : **{matching['ged_xrefs_unassigned']}** ; INDI à nom normalisé vide : **{matching['ged_indi_with_empty_normalized_name']}** ; les listes ne coïncident pas."
        )
    family_structure = structure["families"]
    gw_family_details = family_structure["unmatched_gw_family_details"]
    ged_family_details = family_structure["unmatched_ged_family_details"]
    gw_empty_with_candidate = [
        item for item in gw_family_details
        if not item["members"] and item["ged_families_with_same_members"]
    ]
    ged_only_without_unassigned = [
        item for item in ged_family_details if not item["contains_unassigned_person"]
    ]
    lines += [
        f"- Liens enfant GW sans équivalent GEDCOM : **{sum(structure['children']['gw_only_by_xref'].values())}**.",
        f"- Liens HUSB/WIFE sans FAMS réciproque : **{len(structure['fams_links']['husb_wife_without_fams_backlink'])}**.",
        f"- Signatures de familles non appariées : GED **{len(ged_family_details)}**, GW **{len(gw_family_details)}**, solde **{len(gw_family_details) - len(ged_family_details)}**.",
        f"- Dont **{len(family_structure['unmatched_ged_families_with_unassigned_person'])}** familles GED avec personne non assignée, **{len(gw_empty_with_candidate)}** familles GW sans membre avec candidat GED de mêmes membres, et **{len(ged_only_without_unassigned)}** familles GED seules sans personne non assignée.",
        "",
        "## Identité des fiches",
        "",
        "| Export | matched | unmatched | ambiguous | insufficient | conflict |",
        "|---|---:|---:|---:|---:|---:|",
    ]
    for label in ("ged", "gw"):
        counts = report[label]["identity_counts"]
        lines.append(
            f"| {label.upper()} | {counts.get('matched', 0)} | {counts.get('unmatched', 0)} | "
            f"{counts.get('ambiguous', 0)} | {counts.get('insufficient', 0)} | {counts.get('conflict', 0)} |"
        )
    lines += ["", "## Propriétés comparées", ""]
    for label in ("ged", "gw"):
        summary = report[label]["comparison"]["property_summary"]
        lines += [
            f"### {label.upper()} — {summary['total']} occurrences brutes, {summary['deduplicated_total']} après déduplication",
            "", "| Statut | Brut | Dédupliqué |", "|---|---:|---:|",
        ]
        statuses = sorted(set(summary["by_status"]) | set(summary["deduplicated_by_status"]))
        lines += [
            f"| {status} | {summary['by_status'].get(status, 0)} | {summary['deduplicated_by_status'].get(status, 0)} |"
            for status in statuses
        ]
        lines.append("")
    lines += ["## Accès et confidentialité", ""]
    access = report["access"]
    lines += ["| Drapeau export | Nombre |", "|---|---:|"]
    lines += [f"| {key} | {value} |" for key, value in access["export_access_counts"].items()]
    lines += ["", "| Représentation locale | Nombre |", "|---|---:|"]
    lines += [f"| {key} | {value} |" for key, value in access["local_representation_counts"].items()]
    lines += ["", "| Drapeau | signal privé local | pas de signal | non comparable |", "|---|---:|---:|---:|"]
    for key, values in access["local_private_signal_by_access"].items():
        lines.append(f"| {key} | {values.get('private_signal', 0)} | {values.get('no_private_signal', 0)} | {values.get('not_comparable', 0)} |")
    lines += ["", f"Total des personnes avec signal privé local dans toute la base : **{access['local_private_signal_total_all_db_persons']}**.", ""]
    raw_tags = inv["gw"]["raw_tag_inventory"]["by_tag"]
    lines += [
        f"Statuts d’union bruts : `#noment` (**{raw_tags.get('noment', {}).get('fam', 0)}**, NoMention) et `#pacs` (**{raw_tags.get('pacs', {}).get('fam', 0)}** dans les en-têtes `fam`). NoMention ne prouve ni un mariage ni l’absence de mariage.",
        "", access["local_schema"], "", access["caution"], "", "## Propriétés non mappées prioritaires", "",
    ]
    for label in ("ged", "gw"):
        paths = report[label]["comparison"]["property_summary"]["by_path"]
        unmapped = [(path, values["statuses"].get("unmapped", 0)) for path, values in paths.items()
                    if values["statuses"].get("unmapped")]
        lines.append(f"### {label.upper()}")
        lines += [f"- `{path}` : {count}" for path, count in sorted(unmapped, key=lambda item: item[1], reverse=True)[:30]]
        lines.append("")
    lines += [
        "## Limites de lecture",
        "",
        "- `missing_local` peut concerner un champ d'un événement trouvé, pas forcément l'événement entier ; voir `local_event_found` dans le JSON détaillé.",
        "- `code_geneweb_non_date` conserve un code brut (`od`, `?`, `0`, etc.) sans le transformer en date ; `no_field_compared` signifie qu'aucun champ ne permet un verdict, pas une égalité.",
        "- Pour `od`, le conteneur peut être `normalized` (compatibilité de précision) tandis que le champ DATE reste `code_geneweb_non_date`, même si l'identité est non résolue. Pour une source seule, le conteneur reste `no_field_compared` et le verdict de citation est porté par SOUR.",
        "- `no_local_relation` signifie que le contexte de relation n'a pas été trouvé ; ce n'est pas une preuve d'absence dans toute la base.",
        "- Les colonnes « Brut » conservent toutes les représentations ; « Dédupliqué » exclut les champs dérivés et les représentations marquées comme réutilisant le même événement local.",
        "- `different` est une différence de valeur à examiner, pas une réfutation automatique.",
        "- `unmapped` signifie qu'aucune représentation locale fiable n'a été identifiée par ce comparateur.",
        "- Les comptes SQLite sont un instantané : d'autres agents peuvent modifier la base entre deux exécutions.",
        "- Aucune proposition de cette comparaison ne doit être appliquée sans sauvegarde, autorisation explicite et entrée `research_log`.",
        "",
    ]
    return "\n".join(lines)


def compare_gw_database(ged_path: Path, gw_path: Path, db_path: Path):
    before = sha256(db_path)
    records = ged.parse_records(read_member(ged_path, GED_MEMBER))
    tree = gm.read_gw(read_member(gw_path, GW_MEMBER).replace("\r\n", "\n"))
    gm.match_exports(tree, records)
    db = load_database(db_path)
    ged_assignments, _ = match_ged_to_database(records, db)
    gw_assignments = match_gw_through_ged(tree, ged_assignments)
    comparison = compare_gw_export(tree, db, gw_assignments)
    after = sha256(db_path)
    return {
        "ged": {"path": str(ged_path), "sha256": sha256(ged_path)},
        "gw": {"path": str(gw_path), "sha256": sha256(gw_path)},
        "db": {
            "path": str(db_path), "sha256_before": before, "sha256_after": after,
            "unchanged": before == after,
            "counts": {name: len(db[name]) for name in ("persons", "events", "relations", "evidence", "sources")},
        },
        "identity_counts": counter_dict(Counter(item["status"] for item in gw_assignments.values())),
        "comparison": comparison,
        "method_limit": (
            "Comparaison GeneWeb descriptive en lecture seule ; le rattachement à la base passe par "
            "l'appariement GEDCOM/GW heuristique et ne prouve pas l'identité."
        ),
    }


def compare_ged_database(ged_path: Path, db_path: Path):
    before = sha256(db_path)
    records = ged.parse_records(read_member(ged_path, GED_MEMBER))
    db = load_database(db_path)
    assignments, relation_views = match_ged_to_database(records, db)
    comparison = compare_ged_export(records, db, assignments, relation_views)
    after = sha256(db_path)
    return {
        "ged": {"path": str(ged_path), "sha256": sha256(ged_path)},
        "db": {
            "path": str(db_path), "sha256_before": before, "sha256_after": after,
            "unchanged": before == after,
            "counts": {name: len(db[name]) for name in ("persons", "events", "relations", "evidence", "sources")},
        },
        "identity_counts": counter_dict(Counter(item["status"] for item in assignments.values())),
        "assignments": [public_assignment(xref, item) for xref, item in sorted(assignments.items())],
        "comparison": comparison,
        "method_limit": (
            "Comparaison descriptive en lecture seule. exact = valeur identique ; normalized = équivalence "
            "après normalisation ; different = valeurs concurrentes ; missing_local = absent de la base ; "
            "unmapped = propriété sans représentation locale identifiée ; not_comparable = identité non résolue."
        ),
    }


def match_database(ged_path: Path, gw_path: Path, db_path: Path):
    before = sha256(db_path)
    records = ged.parse_records(read_member(ged_path, GED_MEMBER))
    tree = gm.read_gw(read_member(gw_path, GW_MEMBER).replace("\r\n", "\n"))
    gm.match_exports(tree, records)
    db = load_database(db_path)
    ged_assignments, _ = match_ged_to_database(records, db)
    gw_assignments = match_gw_through_ged(tree, ged_assignments)
    after = sha256(db_path)
    ged_public = [public_assignment(xref, item) for xref, item in sorted(ged_assignments.items())]
    gw_public = []
    for index, (key, item) in enumerate(gw_assignments.items()):
        gw_public.append({
            "index": index, "gedcom_id": item["gedcom_id"], "status": item["status"],
            "db_id": item["db_id"], "basis": item["basis"],
            "candidate_ids": item["candidate_ids"], "conflicts": item["conflicts"],
        })
    return {
        "ged": {"path": str(ged_path), "sha256": sha256(ged_path)},
        "gw": {"path": str(gw_path), "sha256": sha256(gw_path)},
        "db": {
            "path": str(db_path), "sha256_before": before, "sha256_after": after,
            "unchanged": before == after,
            "counts": {name: len(db[name]) for name in ("persons", "events", "relations", "evidence", "sources")},
        },
        "counts": {
            "ged_by_status": counter_dict(Counter(item["status"] for item in ged_assignments.values())),
            "gw_by_status": counter_dict(Counter(item["status"] for item in gw_assignments.values())),
            "ged_direct_gedcom_id": sum(
                1 for item in ged_assignments.values() if item["basis"] == ["gedcom_id"]
            ),
            "ged_fallback": sum(
                1 for item in ged_assignments.values()
                if item["status"] == "matched" and item["basis"] != ["gedcom_id"]
            ),
            "gw_via_heuristic_ged": sum(1 for item in gw_assignments.values() if item["gedcom_id"]),
        },
        "ged_assignments": ged_public,
        "gw_assignments": gw_public,
        "method_limit": (
            "gedcom_id exact d'abord ; repli nom + au moins deux indices compatibles sans conflit. "
            "Le passage GW -> GED -> base est heuristique et ne constitue pas une preuve d'identité."
        ),
    }


def run_self_tests():
    import tempfile
    import unittest

    def make_db(root):
        path = Path(root) / "synthetic.db"
        connection = sqlite3.connect(path)
        connection.executescript("""
            CREATE TABLE persons (id INTEGER PRIMARY KEY, gedcom_id TEXT, full_name TEXT,
                given_names TEXT, surname TEXT, birth_name TEXT, sex TEXT, notes TEXT);
            CREATE TABLE events (id INTEGER PRIMARY KEY, person_id INTEGER, kind TEXT,
                date TEXT, place TEXT, details TEXT);
            CREATE TABLE relations (id INTEGER PRIMARY KEY, person_a INTEGER, person_b INTEGER, kind TEXT);
            CREATE TABLE sources (id INTEGER PRIMARY KEY, label TEXT, url TEXT, reference TEXT,
                local_file TEXT, consulted TEXT);
            CREATE TABLE evidence (id INTEGER PRIMARY KEY, claim TEXT, event_id INTEGER,
                relation_id INTEGER, source_id INTEGER, certainty TEXT, reader TEXT, notes TEXT);
            INSERT INTO persons VALUES
                (1, '@I1@', 'Alice Martin', 'Alice', 'Martin', NULL, 'F', 'note one\nnote two'),
                (2, NULL, 'Alice Martin', 'Alice', 'Martin', NULL, 'F', NULL),
                (3, NULL, 'Alice Martin', 'Alice', 'Martin', NULL, 'F', NULL),
                (4, NULL, 'Bob Durand', 'Bob', 'Durand', NULL, 'M', NULL),
                (5, NULL, 'Bob Durand', 'Bob', 'Durand', NULL, 'M', NULL),
                (6, NULL, 'Single Candidate', 'Single', 'Candidate', NULL, 'M', NULL),
                (7, NULL, 'Private Person', 'Private', 'Person', NULL, 'F', NULL),
                (8, NULL, 'Public Person', 'Public', 'Person', NULL, 'M', NULL);
            INSERT INTO events VALUES
                (1, 1, 'naissance', '1/1/1900', 'Paris', NULL),
                (2, 1, 'décès', '1/1/1980', 'Lyon', NULL),
                (3, 2, 'naissance', '1/1/1901', 'Paris', NULL),
                (4, 2, 'décès', '1/1/1981', 'Lyon', NULL),
                (5, 3, 'naissance', '1/1/1902', 'Paris', NULL),
                (6, 3, 'décès', '1/1/1982', 'Lyon', NULL),
                (7, 4, 'naissance', '1/1/1910', 'Paris', NULL),
                (8, 4, 'décès', '1/1/1990', 'Lyon', NULL),
                (9, 5, 'naissance', '1/1/1910', 'Paris', NULL),
                (10, 5, 'décès', '1/1/1990', 'Lyon', NULL),
                (11, 6, 'naissance', '1/1/1920', 'Paris', NULL),
                (12, 7, 'naissance', '1/1/1950', 'Paris', 'Note_naissance'),
                (13, 8, 'naissance', '1/1/1880', 'Lyon', NULL),
                (14, 1, 'mariage', '1/1/1920', 'Lyon', NULL),
                (15, 2, 'mariage', '1/1/1920', 'Lyon', NULL),
                (16, 7, 'décès', NULL, NULL, NULL),
                (17, 6, 'résidence', '1/1/2000', 'Paris', NULL),
                (18, 6, 'résidence', '1/1/2010', 'Lyon', NULL);
            INSERT INTO relations VALUES
                (1, 1, 2, 'époux'),
                (2, 1, 2, 'parent');
            INSERT INTO sources VALUES
                (1, 'Source une', NULL, NULL, 'photo.jpg', NULL),
                (2, 'Other', NULL, NULL, 'other.jpg', NULL);
            INSERT INTO evidence VALUES
                (1, 'fiche Alice', 1, NULL, 1, 'B', 'test', NULL),
                (2, 'autre source Alice', 1, NULL, 2, 'B', 'test', NULL),
                (3, 'union Alice', NULL, 1, 1, 'B', 'test', 'note relation');
        """)
        connection.close()
        return path

    GED = """0 HEAD
1 SOUR TEST
0 @I1@ INDI
1 NAME Alice /Martin/
1 SEX F
1 NOTE note one
1 NOTE note two
1 BIRT
2 DATE 1 JAN 1900
2 PLAC Paris
2 SOUR Source une
1 DEAT
2 DATE 1 JAN 1980
2 PLAC Lyon
1 OBJE
2 FILE photo.jpg
1 XXXX unknown
1 FAMS @F1@
0 @I2@ INDI
1 NAME Alice /Martin/
1 SEX F
1 BIRT
2 DATE 1 JAN 1901
2 PLAC Paris
1 DEAT
2 DATE 1 JAN 1981
2 PLAC Lyon
1 OBJE
2 FILE other.jpg
1 FAMS @F1@
0 @I3@ INDI
1 NAME Missing /Person/
1 BIRT
2 DATE 1 JAN 1905
0 @I4@ INDI
1 NAME No /Homonym/
0 @I5@ INDI
1 NAME Alice /Martin/
1 BIRT
2 DATE 1 JAN 1906
0 @I6@ INDI
1 NAME Bob /Durand/
1 BIRT
2 DATE 1 JAN 1910
2 PLAC Paris
1 DEAT
2 DATE 1 JAN 1990
2 PLAC Lyon
0 @I7@ INDI
1 NAME Single /Candidate/
1 BIRT
2 DATE 1 JAN 1920
2 PLAC Paris
0 @F1@ FAM
1 HUSB @I1@
1 WIFE @I2@
1 CHIL @I3@
1 MARR
2 DATE 1 JAN 1920
2 PLAC Lyon
2 SOUR Source une
2 NOTE note mariage
0 TRLR
"""

    GW = """gwplus
encoding: utf-8

fam Martin Alice.2 #image photo.jpg #apriv 1/1/1950 #bp Paris od + #noment mf Durand Bob #apubl 1/1/1880 #bp Lyon
src Source_famille
comm Commentaire
cbp Paris
wit: h Temoin Test
fevt
#marr 1/1/1920 #mp Lyon #ms Source_mariage
note Note_mariage
#foo bar
end fevt
beg
- h Charles.1 #apriv 1/1/1951 #bp Paris
end
pevt Martin Alice.2
#birt 1/1/1950 #bp Paris #bs Source_naissance
note Note_naissance
#foo bar
#deat
end pevt
notes Martin Alice.2
Note_privee
end notes
"""

    class ComparatorTests(unittest.TestCase):
        def setUp(self):
            self.temp = tempfile.TemporaryDirectory()
            self.db = load_database(make_db(self.temp.name))

        def tearDown(self):
            self.temp.cleanup()

        def test_normalization_and_event_reuse(self):
            self.assertEqual(normalize_date("1 JAN 1900"), normalize_date("1/1/1900"))
            self.assertEqual(value_status("Paris", " paris ", normalize_place), "normalized")
            self.assertEqual(value_status("Paris", "Lyon", normalize_place), "different")
            external = {"kind": "naissance", "date": "1/1/1900", "place": "Paris"}
            local = [
                {"id": 1, "kind": "naissance", "date": "1/1/1900", "place": "Paris", "details": None},
                {"id": 2, "kind": "naissance", "date": "1/1/1900", "place": "Paris", "details": None},
            ]
            event, status = match_local_event(external, local, {1, 2})
            self.assertIsNotNone(event)
            self.assertIsNone(status)
            self.assertTrue(external["_reused_local_event"])
            ambiguous = {"kind": "naissance", "date": None, "place": None}
            different = [dict(local[0], place="Lyon"), dict(local[1], place="Nice")]
            event, status = match_local_event(ambiguous, different, {1, 2})
            self.assertIsNone(event)
            self.assertEqual(status, "ambiguous")

        def test_identity_statuses_and_relations(self):
            records = ged.parse_records(GED)
            assignments, relations = match_ged_to_database(records, self.db)
            expected = {
                "@I1@": "matched", "@I2@": "matched", "@I3@": "unmatched",
                "@I4@": "unmatched", "@I5@": "conflict", "@I6@": "ambiguous",
                "@I7@": "insufficient",
            }
            self.assertEqual({key: value["status"] for key, value in assignments.items()}, expected)
            self.assertEqual(assignments["@I2@"]["db_id"], 2)
            self.assertTrue(find_local_relations(self.db, "conjoint", 1, 2))
            self.assertTrue(find_local_relations(self.db, "parent", 1, 2))
            comparison = compare_ged_export(records, self.db, assignments, relations)
            family = comparison["families"][0]
            spouse = next(item for item in family["properties"] if item["path"] == "FAM._relation.conjoint")
            self.assertEqual(spouse["status"], "exact")
            self.assertEqual(comparison["metadata"][0]["status"], "metadata")

        def test_ged_notes_unknown_and_media(self):
            records = ged.parse_records(GED)
            assignments, relations = match_ged_to_database(records, self.db)
            nodes = {node["xref"]: node for node in records if node["tag"] == "INDI"}
            first = compare_ged_person(nodes["@I1@"], assignments["@I1@"], assignments, relations, self.db)
            notes = [item for item in first["properties"] if item["path"] == "INDI.NOTE"]
            self.assertEqual(len(notes), 2)
            self.assertTrue(all(item["status"] == "normalized" for item in notes))
            self.assertEqual(next(item for item in first["properties"] if item["path"] == "INDI.XXXX")["status"], "unmapped")
            first_media = next(item for item in first["properties"] if item["path"] == "INDI.OBJE.FILE")
            self.assertEqual(first_media["status"], "not_comparable")
            self.assertEqual(first_media["media_match_status"], "exact")
            second = compare_ged_person(nodes["@I2@"], assignments["@I2@"], assignments, relations, self.db)
            second_media = next(item for item in second["properties"] if item["path"] == "INDI.OBJE.FILE")
            self.assertEqual(second_media["status"], "not_comparable")
            self.assertEqual(second_media["media_match_status"], "different")
            unrelated_media = media_values(person_evidence(self.db, 6), self.db)
            self.assertEqual(unrelated_media, [])
            self.assertEqual(media_status("other.jpg", unrelated_media), "missing_local")

        def test_gw_privacy_unknown_and_roundtrip(self):
            tree = gm.read_gw(GW)
            self.assertEqual(gm.write_gw(tree), GW)
            self.assertEqual(gm.access_counts(tree), Counter({"#apriv": 2, "#apubl": 1}))
            union = gw_union_status(tree.families()[0])
            self.assertEqual(union["status"], "no_mention")
            self.assertEqual(union["sex_check"], "mf")
            assignments = {}
            for key, person in tree.persons.items():
                db_id = 8 if person.given.startswith("Charles") else 7
                if person.given.startswith("Bob"):
                    db_id = 4
                assignments[key] = {
                    "status": "matched", "db_id": db_id, "gedcom_id": None,
                    "basis": ["synthetic"], "candidate_ids": [db_id], "conflicts": [],
                }
            access = access_report(tree, assignments, self.db)
            self.assertEqual(access["export_access_counts"], {"#apriv": 2, "#apubl": 1})
            self.assertEqual(len(access["exceptions"]), 2)
            comparison = compare_gw_export(tree, self.db, assignments)
            statuses = [item["status"] for item in comparison["people"][0]["properties"]]
            self.assertIn("unmapped", statuses)
            unknown = [item for person in comparison["people"] for item in person["properties"]
                       if item["path"].endswith("#foo")]
            self.assertTrue(unknown)
            self.assertTrue(all(item["status"] == "unmapped" for item in unknown))

        def test_non_date_codes_and_no_field_status(self):
            local_death = {"id": 90, "kind": "décès", "date": None, "place": None, "details": None}
            external = {"kind": "décès", "date": "od", "place": None, "details": None, "source": None}
            event, status = match_local_event(external, [local_death], set())
            self.assertEqual(event["id"], 90)
            self.assertIsNone(status)
            self.assertEqual(event_value_status(external, local_death), "normalized")
            reused_code = dict(external)
            event, status = match_local_event(
                reused_code, [dict(local_death, date="1/1/1980")], {90}
            )
            self.assertEqual(event["id"], 90)
            self.assertIsNone(status)
            self.assertEqual(event_value_status(reused_code, dict(local_death, date="1/1/1980")), "normalized")
            source_only = {"kind": "décès", "date": None, "place": None, "details": None, "source": "Source"}
            event, status = match_local_event(source_only, [local_death], {90})
            self.assertEqual(event["id"], 90)
            self.assertIsNone(status)
            self.assertEqual(event_value_status(source_only, local_death), "no_field_compared")
            records = []
            node = {"tag": "DEAT", "children": [{"tag": "DATE", "value": "od", "children": []}]}
            compare_event_node(records, node, "X", external, local_death, None, self.db, set())
            date_item = next(item for item in records if item["path"] == "X.DATE")
            self.assertEqual(date_item["status"], "code_geneweb_non_date")
            self.assertEqual(date_item["date_code_meaning"], "deceased_date_unknown")
            placeholder = {"kind": "naissance", "date": "0", "place": None, "details": None}
            local_birth = {"id": 91, "kind": "naissance", "date": "1/1/1900", "place": None, "details": None}
            self.assertEqual(event_value_status(placeholder, local_birth), "not_comparable")
            event, status = match_local_event(placeholder, [local_birth], set())
            self.assertIsNone(event)
            self.assertEqual(status, "not_comparable")
            bare = {"kind": "décès", "date": None, "place": None, "details": None, "source": None}
            self.assertEqual(event_value_status(bare, local_death), "no_field_compared")
            event, status = match_local_event(
                bare, [local_death, dict(local_death, id=92, date="1/1/1980")], set()
            )
            self.assertIsNone(event)
            self.assertEqual(status, "ambiguous")

        def test_info_pevt_share_match_and_details_notes(self):
            tree = gm.read_gw(GW)
            alice = next(person for person in tree.persons.values() if person.given.startswith("Alice"))
            assignment = {
                "status": "matched", "db_id": 7, "gedcom_id": None,
                "basis": ["synthetic"], "candidate_ids": [7], "conflicts": [],
            }
            result = compare_gw_person(alice, assignment, tree, self.db)
            properties = result["properties"]
            info = next(item for item in properties if item["path"] == "GW.event.info.birth")
            pevt = next(item for item in properties if item["path"] == "GW.event.pevt.#birt")
            self.assertEqual(info["local"]["id"], 12)
            self.assertEqual(pevt["local"]["id"], 12)
            self.assertTrue(pevt["duplicate_representation"])
            info_death = next(item for item in properties if item["path"] == "GW.event.info.death")
            pevt_death = next(item for item in properties if item["path"] == "GW.event.pevt.#deat")
            self.assertEqual(info_death["local"]["id"], 16)
            self.assertEqual(pevt_death["local"]["id"], 16)
            self.assertEqual(pevt_death["status"], "no_field_compared")
            self.assertTrue(pevt_death["duplicate_representation"])
            direct = next(item for item in properties if item["path"] == "GW.info.birth")
            self.assertTrue(direct["derived_representation"])
            note = next(item for item in properties if item["path"] == "GW.event.pevt.#birt.NOTE")
            self.assertIn(note["status"], ("exact", "normalized"))
            self.assertNotEqual(note["status"], "missing_local")
            self.assertIn("events.details", note["local_note_representation"])
            summary = property_summary(properties)
            self.assertLess(summary["deduplicated_total"], summary["total"])

        def test_same_tag_pevt_events_keep_distinct_matches(self):
            person = gm.Person("Test", "Dual", 0)
            person.sex = "M"
            person.access = "#apubl"
            person.events = [
                ["#resi 1/1/2000 #p Paris"],
                ["#resi 1/1/2010 #p Lyon"],
            ]
            tree = gm.Tree()
            tree.persons = {person.key: person}
            assignment = {
                "status": "matched", "db_id": 6, "gedcom_id": None,
                "basis": ["synthetic"], "candidate_ids": [6], "conflicts": [],
            }
            result = compare_gw_person(person, assignment, tree, self.db)
            containers = [
                item for item in result["properties"]
                if item["path"] == "GW.event.pevt.#resi"
            ]
            self.assertEqual(len(containers), 2)
            by_date = {item["raw"]["date"]: item["local"]["id"] for item in containers}
            self.assertEqual(by_date, {"1/1/2000": 17, "1/1/2010": 18})

        def test_duplicate_gedcom_id_is_ambiguous(self):
            import copy
            db = copy.deepcopy(self.db)
            db["persons"][2]["gedcom_id"] = "@I1@"
            records = ged.parse_records(GED)
            assignments, _ = match_ged_to_database(records, db)
            self.assertEqual(assignments["@I1@"]["status"], "ambiguous")

    suite = unittest.defaultTestLoader.loadTestsFromTestCase(ComparatorTests)
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    return {
        "success": result.wasSuccessful(), "tests": result.testsRun,
        "failures": len(result.failures), "errors": len(result.errors),
        "database": "base SQLite temporaire jetable ; arbre.db non ouvert",
    }


def write_json(path: Path, payload) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(payload, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="command", required=True)
    for command in ("inventory", "match-exports"):
        subparser = subparsers.add_parser(command)
        subparser.add_argument("--ged", type=Path, required=True)
        subparser.add_argument("--gw", type=Path, required=True)
        subparser.add_argument("--json", type=Path, required=True)
    schema_parser = subparsers.add_parser("db-schema")
    schema_parser.add_argument("--db", type=Path, required=True)
    schema_parser.add_argument("--json", type=Path, required=True)
    match_db_parser = subparsers.add_parser("match-db")
    match_db_parser.add_argument("--ged", type=Path, required=True)
    match_db_parser.add_argument("--gw", type=Path, required=True)
    match_db_parser.add_argument("--db", type=Path, required=True)
    match_db_parser.add_argument("--json", type=Path, required=True)
    compare_ged_parser = subparsers.add_parser("compare-ged")
    compare_ged_parser.add_argument("--ged", type=Path, required=True)
    compare_ged_parser.add_argument("--db", type=Path, required=True)
    compare_ged_parser.add_argument("--json", type=Path, required=True)
    compare_gw_parser = subparsers.add_parser("compare-gw")
    compare_gw_parser.add_argument("--ged", type=Path, required=True)
    compare_gw_parser.add_argument("--gw", type=Path, required=True)
    compare_gw_parser.add_argument("--db", type=Path, required=True)
    compare_gw_parser.add_argument("--json", type=Path, required=True)
    compare_parser = subparsers.add_parser("compare")
    compare_parser.add_argument("--ged", type=Path, required=True)
    compare_parser.add_argument("--gw", type=Path, required=True)
    compare_parser.add_argument("--db", type=Path, required=True)
    compare_parser.add_argument("--json", type=Path, required=True)
    compare_parser.add_argument("--summary-json", type=Path)
    compare_parser.add_argument("--markdown", type=Path)
    subparsers.add_parser("self-test")
    args = parser.parse_args(argv)

    if args.command == "self-test":
        result = run_self_tests()
        print("Auto-tests synthétiques :", result)
        return 0 if result["success"] else 1
    if args.command == "db-schema":
        report = db_schema(args.db)
        print("Base en lecture seule :", report["counts"])
        print("Empreinte inchangée :", report["unchanged"])
    elif args.command == "match-db":
        report = match_database(args.ged, args.gw, args.db)
        print("Statuts GEDCOM :", report["counts"]["ged_by_status"])
        print("Statuts GeneWeb :", report["counts"]["gw_by_status"])
        print("Base inchangée :", report["db"]["unchanged"])
    elif args.command == "compare-ged":
        report = compare_ged_database(args.ged, args.db)
        print("Identités GEDCOM :", report["identity_counts"])
        print("Propriétés comparées :", report["comparison"]["property_summary"]["by_status"])
        print("Base inchangée :", report["db"]["unchanged"])
    elif args.command == "compare-gw":
        report = compare_gw_database(args.ged, args.gw, args.db)
        print("Identités GeneWeb :", report["identity_counts"])
        print("Propriétés comparées :", report["comparison"]["property_summary"]["by_status"])
        print("Base inchangée :", report["db"]["unchanged"])
    elif args.command == "compare":
        report = compare_all_databases(args.ged, args.gw, args.db)
        print("Identités GEDCOM :", report["ged"]["identity_counts"])
        print("Identités GeneWeb :", report["gw"]["identity_counts"])
        print("Accès GeneWeb :", report["access"]["export_access_counts"])
        print("Base inchangée :", report["hashes"]["db_unchanged"])
        if args.summary_json:
            summary = {
                key: report[key] for key in (
                    "scope", "hashes", "inventory", "export_matching", "db_counts",
                    "access", "coverage", "method_limit",
                )
            }
            for label in ("ged", "gw"):
                summary[label] = {
                    "identity_counts": report[label]["identity_counts"],
                    "compact_comparison": compact_comparison(report[label]["comparison"]),
                    "exceptions": report[label]["exceptions"],
                }
            write_json(args.summary_json, summary)
            print("Synthèse JSON :", args.summary_json)
        if args.markdown:
            args.markdown.parent.mkdir(parents=True, exist_ok=True)
            args.markdown.write_text(render_markdown(report), encoding="utf-8")
            print("Synthèse Markdown :", args.markdown)
    elif args.command == "inventory":
        report = inventory(args.ged, args.gw)
        print(
            "Inventaire :",
            report["ged"]["indi_xrefs"],
            "INDI,",
            report["gw"]["persons"],
            "personnes GW,",
            report["gw"]["families"],
            "familles GW ; round-trip =",
            report["gw"]["roundtrip"]["equal"],
        )
        print("Écarts structurels :", report["structural_deltas"])
    else:
        report = match_exports(args.ged, args.gw)
        print("Appariement GED/GW :", report["counts"])
        print(report["method_limit"])
    write_json(args.json, report)
    print("Rapport local :", args.json)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
