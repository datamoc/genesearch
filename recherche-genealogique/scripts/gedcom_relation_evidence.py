#!/usr/bin/env python3
"""Select direct GEDCOM citations for family-relation evidence.

Union relations use the MARR citation, then the FAM citation. Parent relations
use the CHIL citation, then the FAM citation. ``None`` means that no direct
citation exists: the caller must explicitly use the import source as level-B
fallback. Citations are never borrowed from a sibling, another family, or a
marriage event to prove parentage.

This module is pure and uses only the Python standard library.
"""


def citation_text(node):
    """Return direct SOUR values in the same form as gedcom_import.py."""
    if not node:
        return ""
    return " ; ".join(
        (child.get("value") or "").strip()
        for child in node.get("children", [])
        if child.get("tag") == "SOUR" and (child.get("value") or "").strip()
    )


def _direct_then_family(direct, family):
    if citation_text(direct):
        return direct
    if citation_text(family):
        return family
    return None


def union_citation_node(family, marriage=None):
    """Return the node carrying the union citation, or None for import fallback."""
    return _direct_then_family(marriage, family)


def parent_citation_node(family, child_node):
    """Return the node carrying this child's parentage citation, or None."""
    return _direct_then_family(child_node, family)


def relation_claim(kind, name_a, name_b):
    """Build a relation claim consistent with consigner.py conventions."""
    if kind == "parent":
        return f"{name_a} parent de {name_b}"
    if kind == "époux":
        return f"{name_a} époux de {name_b}"
    raise ValueError(f"Type de relation non pris en charge : {kind}")
