#!/usr/bin/env python3
"""Integration tests for the candidate GEDCOM relation-evidence import.

Runs only against a temporary database and a synthetic GEDCOM. Never touches
the production arbre.db or the owner's gedcom_import.py.
"""
import gc
import os
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "recherche-genealogique" / "scripts"
CANDIDATE = Path(__file__).with_name("gedcom_import_candidate.py")
IMPORT_LABEL = "Test intégration (relations.ged)"

GEDCOM = """0 HEAD
1 SOUR Test
0 @I1@ INDI
1 NAME Jean /PARENT/
1 SEX M
0 @I2@ INDI
1 NAME Jeanne /PARENT/
1 SEX F
0 @I3@ INDI
1 NAME Anne /ENFANT/
1 SEX F
0 @I4@ INDI
1 NAME Paul /ENFANT/
1 SEX M
0 @I5@ INDI
1 NAME Marc /SANS/
1 SEX M
0 @I6@ INDI
1 NAME Marie /SANS/
1 SEX F
0 @I7@ INDI
1 NAME Léa /SANS/
1 SEX F
0 @I8@ INDI
1 NAME Luc /FAMILLE/
1 SEX M
0 @I9@ INDI
1 NAME Louise /FAMILLE/
1 SEX F
0 @F1@ FAM
1 SOUR citation famille
1 HUSB @I1@
1 WIFE @I2@
1 MARR
2 DATE 1 JAN 1900
2 PLAC Ville Test
2 SOUR citation mariage
1 CHIL @I3@
2 SOUR citation enfant 1
1 CHIL @I4@
0 @F2@ FAM
1 HUSB @I5@
1 WIFE @I6@
1 CHIL @I7@
0 @F3@ FAM
1 SOUR citation famille 3
1 HUSB @I8@
1 WIFE @I9@
1 MARR
2 DATE 3 MAR 1920
2 PLAC Autre Ville
0 TRLR
"""


def xref(value):
    return value if value.startswith("@") else f"@{value}@"


class CandidateImportTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory(prefix="gedcom-candidate-")
        directory = Path(cls.temp.name)
        cls.db_path = directory / "candidate.db"
        ged_path = directory / "relations.ged"
        ged_path.write_text(GEDCOM, encoding="utf-8")
        with sqlite3.connect(cls.db_path) as connection:
            connection.executescript((SCRIPTS / "schema.sql").read_text(encoding="utf-8"))
        env = os.environ.copy()
        env["PYTHONPATH"] = str(SCRIPTS) + os.pathsep + env.get("PYTHONPATH", "")
        env["PYTHONIOENCODING"] = "utf-8"
        env["GENEALOGIE_LANG"] = "fr"
        cls.result = subprocess.run(
            [sys.executable, str(CANDIDATE), str(ged_path), str(cls.db_path),
             "--label", "Test intégration"],
            cwd=str(ROOT), env=env, capture_output=True, text=True, timeout=30,
        )
        if cls.result.returncode != 0:
            raise AssertionError(
                f"Import candidate failed ({cls.result.returncode})\n"
                f"stdout: {cls.result.stdout}\nstderr: {cls.result.stderr}"
            )
        cls.db = sqlite3.connect(cls.db_path)
        cls.db.row_factory = sqlite3.Row

    @classmethod
    def tearDownClass(cls):
        cls.db.close()
        cls.db = None
        gc.collect()
        cls.temp.cleanup()

    def relation_proofs(self, kind, person_a, person_b):
        rows = self.db.execute(
            """SELECT e.claim, e.event_id, e.relation_id, e.certainty, e.reader,
                      s.label AS source_label
               FROM relations r
               JOIN persons a ON a.id = r.person_a
               JOIN persons b ON b.id = r.person_b
               JOIN evidence e ON e.relation_id = r.id
               LEFT JOIN sources s ON s.id = e.source_id
               WHERE r.kind = ? AND a.gedcom_id = ? AND b.gedcom_id = ?""",
            (kind, xref(person_a), xref(person_b)),
        ).fetchall()
        self.assertEqual(len(rows), 1, (kind, person_a, person_b, [dict(r) for r in rows]))
        return rows[0]

    def test_counts_and_integrity(self):
        self.assertEqual(self.db.execute("SELECT COUNT(*) FROM persons").fetchone()[0], 9)
        self.assertEqual(self.db.execute("SELECT COUNT(*) FROM events").fetchone()[0], 4)
        self.assertEqual(self.db.execute("SELECT COUNT(*) FROM relations").fetchone()[0], 9)
        self.assertEqual(self.db.execute("SELECT COUNT(*) FROM evidence").fetchone()[0], 13)
        self.assertEqual(self.db.execute("PRAGMA integrity_check").fetchone()[0], "ok")
        self.assertEqual(len(self.db.execute("PRAGMA foreign_key_check").fetchall()), 0)

    def test_union_citation_priority_and_import_fallback(self):
        direct = self.relation_proofs("époux", "I1", "I2")
        self.assertEqual(direct["source_label"], "citation mariage")
        fallback = self.relation_proofs("époux", "I5", "I6")
        self.assertEqual(fallback["source_label"], IMPORT_LABEL)
        family = self.relation_proofs("époux", "I8", "I9")
        self.assertEqual(family["source_label"], "citation famille 3")

    def test_parent_citations_never_cross_children_or_marriage(self):
        for parent in ("I1", "I2"):
            first = self.relation_proofs("parent", parent, "I3")
            self.assertEqual(first["source_label"], "citation enfant 1")
            second = self.relation_proofs("parent", parent, "I4")
            self.assertEqual(second["source_label"], "citation famille")
            self.assertNotEqual(second["source_label"], "citation enfant 1")
        for parent in ("I5", "I6"):
            proof = self.relation_proofs("parent", parent, "I7")
            self.assertEqual(proof["source_label"], IMPORT_LABEL)
        parent_sources = [row[0] for row in self.db.execute(
            """SELECT s.label FROM evidence e
               JOIN relations r ON r.id = e.relation_id
               LEFT JOIN sources s ON s.id = e.source_id
               WHERE r.kind = 'parent'"""
        )]
        self.assertNotIn("citation mariage", parent_sources)

    def test_relation_evidence_shape_and_claims(self):
        rows = self.db.execute(
            """SELECT e.claim, e.event_id, e.relation_id, e.certainty, e.reader
               FROM evidence e WHERE e.relation_id IS NOT NULL"""
        ).fetchall()
        self.assertEqual(len(rows), 9)
        self.assertTrue(all(row["event_id"] is None for row in rows))
        self.assertTrue(all(row["certainty"] == "B" and row["reader"] == "import" for row in rows))
        relation_ids = {row[0] for row in self.db.execute("SELECT id FROM relations")}
        self.assertEqual({row["relation_id"] for row in rows}, relation_ids)
        union = self.relation_proofs("époux", "I1", "I2")
        self.assertEqual(union["claim"], "Jean PARENT époux de Jeanne PARENT")
        parent = self.relation_proofs("parent", "I1", "I3")
        self.assertEqual(parent["claim"], "Jean PARENT parent de Anne ENFANT")

    def test_existing_event_proof_behavior_is_preserved(self):
        rows = self.db.execute(
            """SELECT p.gedcom_id, e.relation_id, s.label AS source_label
               FROM evidence e
               JOIN events ev ON ev.id = e.event_id
               JOIN persons p ON p.id = ev.person_id
               LEFT JOIN sources s ON s.id = e.source_id
               ORDER BY p.gedcom_id"""
        ).fetchall()
        self.assertEqual(len(rows), 4)
        self.assertTrue(all(row["relation_id"] is None for row in rows))
        self.assertEqual(
            [(row["gedcom_id"], row["source_label"]) for row in rows],
            [("@I1@", "citation mariage"), ("@I2@", "citation mariage"),
             ("@I8@", IMPORT_LABEL), ("@I9@", IMPORT_LABEL)],
        )

    def test_every_evidence_row_has_a_target(self):
        count = self.db.execute(
            "SELECT COUNT(*) FROM evidence WHERE event_id IS NULL AND relation_id IS NULL"
        ).fetchone()[0]
        self.assertEqual(count, 0)


if __name__ == "__main__":
    unittest.main()
