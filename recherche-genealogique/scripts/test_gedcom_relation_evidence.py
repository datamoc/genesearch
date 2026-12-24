#!/usr/bin/env python3
"""Regression tests for direct GEDCOM relation-citation selection."""
import unittest

from gedcom_relation_evidence import (
    citation_text,
    parent_citation_node,
    relation_claim,
    union_citation_node,
)


def node(tag, *sources, children=None):
    return {
        "level": 1,
        "tag": tag,
        "value": "",
        "xref": None,
        "children": [
            {"level": 2, "tag": "SOUR", "value": source, "xref": None, "children": []}
            for source in sources
        ] + list(children or []),
    }


class CitationSelectionTest(unittest.TestCase):
    def test_union_prefers_marr_citation_over_family(self):
        family = node("FAM", "source FAM")
        marriage = node("MARR", "source MARR")
        self.assertIs(union_citation_node(family, marriage), marriage)

    def test_union_falls_back_to_direct_family_citation(self):
        family = node("FAM", "source FAM")
        self.assertIs(union_citation_node(family, node("MARR")), family)
        self.assertIs(union_citation_node(family), family)

    def test_union_without_direct_citation_requires_import_fallback(self):
        family = node("FAM")
        self.assertIsNone(union_citation_node(family, node("MARR")))

    def test_parent_prefers_this_childs_citation_over_family(self):
        family = node("FAM", "source FAM")
        child = node("CHIL", "source CHIL")
        self.assertIs(parent_citation_node(family, child), child)

    def test_parent_falls_back_to_direct_family_citation(self):
        family = node("FAM", "source FAM")
        self.assertIs(parent_citation_node(family, node("CHIL")), family)

    def test_parent_never_borrows_a_siblings_citation(self):
        sibling = node("CHIL", "source autre enfant")
        child = node("CHIL")
        family = node("FAM", children=[child, sibling])
        self.assertIsNone(parent_citation_node(family, child))

    def test_parent_never_borrows_marriage_citation(self):
        marriage = node("MARR", "source mariage")
        child = node("CHIL")
        family = node("FAM", children=[marriage, child])
        self.assertIsNone(parent_citation_node(family, child))

    def test_only_direct_nonblank_sources_are_joined_in_order(self):
        family = node("FAM", " source 1 ", "", "source 2")
        self.assertEqual(citation_text(family), "source 1 ; source 2")
        self.assertEqual(citation_text(None), "")


class RelationClaimTest(unittest.TestCase):
    def test_claims_match_consigner_conventions(self):
        self.assertEqual(relation_claim("parent", "Jean PARENT", "Anne ENFANT"),
                         "Jean PARENT parent de Anne ENFANT")
        self.assertEqual(relation_claim("époux", "Jean EPI", "Anne EPOUSE"),
                         "Jean EPI époux de Anne EPOUSE")

    def test_unknown_relation_kind_is_rejected(self):
        with self.assertRaises(ValueError):
            relation_claim("ami", "A", "B")


if __name__ == "__main__":
    unittest.main()
