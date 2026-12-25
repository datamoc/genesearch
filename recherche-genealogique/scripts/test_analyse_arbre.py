#!/usr/bin/env python3
"""Tests for the default root person (sosa 1) read from the parametres table.

Synthetic temporary database only; never touches the production arbre.db.
"""
import sqlite3
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from analyse_arbre import Tree  # noqa: E402

SCHEMA_MIN = """
CREATE TABLE persons (id INTEGER PRIMARY KEY, gedcom_id TEXT, full_name TEXT,
                      given_names TEXT, surname TEXT, birth_name TEXT, sex TEXT, notes TEXT);
CREATE TABLE events (id INTEGER PRIMARY KEY, person_id INTEGER, kind TEXT,
                     date TEXT, place TEXT, details TEXT);
CREATE TABLE relations (id INTEGER PRIMARY KEY, person_a INTEGER, person_b INTEGER, kind TEXT);
CREATE TABLE research_log (id INTEGER PRIMARY KEY, searched_on TEXT, base TEXT, query TEXT,
                           period TEXT, result TEXT, next_step TEXT);
"""


class DefaultRacineTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.arbres = []
        self.db = Path(self.tmp.name) / "test.db"
        conn = sqlite3.connect(self.db)
        conn.executescript(SCHEMA_MIN)
        conn.executemany("INSERT INTO persons (id, full_name) VALUES (?,?)",
                         [(1, "Alice AINIE"), (2, "Bob AINIE"), (3, "Chloe AINIE")])
        conn.executemany("INSERT INTO relations (person_a, person_b, kind) VALUES (?,?,?)",
                         [(1, 3, "parent"), (2, 3, "parent")])
        conn.commit()
        conn.close()

    def tearDown(self):
        for t in self.arbres:
            t.db.close()  # release le verrou Windows avant la suppression du dossier
        self.tmp.cleanup()

    def tree(self):
        t = Tree(str(self.db))
        self.arbres.append(t)
        return t

    def test_sans_table_parametres(self):
        # Base créée avant le paramètre : pas de table -> pas de racine par défaut.
        self.assertIsNone(self.tree().default_racine())

    def test_avec_racine_memorisee(self):
        conn = sqlite3.connect(self.db)
        conn.execute("CREATE TABLE parametres (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL)")
        conn.execute("INSERT INTO parametres VALUES ('racine_person_id', '3')")
        conn.commit()
        conn.close()
        t = self.tree()
        self.assertEqual(t.default_racine(), "3")
        # root_set avec la racine par défaut : ancêtres de la personne 3.
        gens = t.root_set(t.default_racine())
        self.assertEqual(gens, {3: 0, 1: 1, 2: 1})

    def test_cle_absente(self):
        conn = sqlite3.connect(self.db)
        conn.execute("CREATE TABLE parametres (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL)")
        conn.execute("INSERT INTO parametres VALUES ('autre_cle', 'x')")
        conn.commit()
        conn.close()
        self.assertIsNone(self.tree().default_racine())

    def test_root_set_sans_racine_inchange(self):
        # Sans racine (ni option ni paramètre), chaque personne est à génération 0.
        t = self.tree()
        self.assertEqual(t.root_set(None), {1: 0, 2: 0, 3: 0})


if __name__ == "__main__":
    unittest.main()
