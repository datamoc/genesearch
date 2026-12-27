#!/usr/bin/env python3
"""Tests unitaires des scripts d'audit et de recherche ajoutés (données fictives uniquement)."""
import io
import sqlite3
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path

import audit_0_1_parents
import audit_all_branches
import audit_suspect_unsourced
import calcul_consanguinite
import fiche_detail
import generations
import grep_base
import lieu
import statistiques

SCHEMA = Path(__file__).parent / "schema.sql"


class OutilsAnnexesTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.db = Path(self.tmp.name) / "test.db"
        con = sqlite3.connect(self.db)
        con.executescript(SCHEMA.read_text(encoding="utf-8"))
        # Minimal family with one complete G1, one incomplete G2, and one multilingual note
        con.executemany(
            "INSERT INTO persons (id, full_name, sex, notes) VALUES (?,?,?,?)",
            [
                (1, "Enfant TEST", "F", None),
                (2, "Père TEST", "M", "Note avec référence Ehedispens."),
                (3, "Mère EXEMPLE", "F", "Dispense du 4e degré de consanguinité."),
                (4, "Grand-père TEST", "M", None),
                (5, "Grand-mère TEST", "F", None),
            ],
        )
        con.executemany(
            "INSERT INTO relations (id, person_a, person_b, kind) VALUES (?,?,?,?)",
            [
                (1, 2, 1, "parent"),
                (2, 3, 1, "parent"),
                (3, 2, 3, "époux"),
                (4, 4, 2, "parent"),
                (5, 5, 2, "parent"),
            ],
        )
        con.executemany(
            "INSERT INTO events (id, person_id, kind, date, place, details) VALUES (?,?,?,?,?,?)",
            [
                (1, 1, "naissance", "1900-01-01", "Rodez, Aveyron, France", None),
                (2, 2, "naissance", "1870-05-10", "Rodez, Aveyron, France", None),
                (3, 3, "naissance", "1872-03-15", "Espalion, Aveyron, France", None),
                (4, 4, "naissance", "1840-01-01", "Rodez, Aveyron, France", None),
                (5, 5, "décès", "1910-01-01", "Rodez, Aveyron, France", None),
            ],
        )
        con.execute("INSERT INTO parametres (cle, valeur) VALUES ('racine_person_id', '1')")
        con.execute(
            "INSERT INTO sources (id, label, reference) VALUES (1, 'Registre fictif', 'Dispense consanguinitatis 1899')"
        )
        con.execute(
            "INSERT INTO evidence (id, event_id, source_id, certainty, claim) VALUES (1, 1, 1, 'A', 'Acte lu')"
        )
        con.commit()
        con.close()

    def test_generations_complete_and_missing(self):
        res = generations.analyse_generations(self.db, root_id=1)
        self.assertEqual(res["highest_full"], 1)
        self.assertEqual(res["first_incomplete_gen"], 2)
        self.assertEqual(len(res["missing"]), 1)
        self.assertEqual(res["missing"][0][1], 3)  # Mère EXEMPLE missing both parents

    def test_grep_base_multilingual_and_or(self):
        # Accent-insensitive AND search
        hits, total = grep_base.search_db(self.db, ["consanguinite", "degre"], match_any=False)
        self.assertEqual(total, 1)
        self.assertEqual(hits[0][0], "persons")

        # Arbitrary-language OR search across tables
        hits_or, total_or = grep_base.search_db(self.db, ["ehedispens", "consanguinitatis"], match_any=True)
        self.assertEqual(total_or, 2)
        tables = {h[0] for h in hits_or}
        self.assertEqual(tables, {"persons", "sources"})

    def test_calcul_consanguinite_runs(self):
        buf = io.StringIO()
        with redirect_stdout(buf):
            code = calcul_consanguinite.main([str(self.db), "1"])
        self.assertEqual(code, 0)
        self.assertIn("F(#1 Enfant TEST) = 0.000000", buf.getvalue())

    def test_audit_and_lookup_scripts_run(self):
        for fn, args in (
            (audit_0_1_parents.main, ["--base", str(self.db), "--root", "1"]),
            (audit_all_branches.main, ["--base", str(self.db), "--root", "1"]),
            (audit_suspect_unsourced.main, ["--base", str(self.db), "--root", "1"]),
            (fiche_detail.main, ["--base", str(self.db), "1"]),
            (lieu.main, ["--base", str(self.db), "--root", "1", "Rodez", "1800", "1950"]),
            (statistiques.main, ["--base", str(self.db), "--root", "1"]),
        ):
            buf = io.StringIO()
            with redirect_stdout(buf):
                self.assertEqual(fn(args), 0)
            self.assertTrue(buf.getvalue().strip())


if __name__ == "__main__":
    unittest.main()
