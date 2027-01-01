#!/usr/bin/env python3
"""Tests of recits.py: places and stories from the command line."""
import json
import os
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).parent
sys.path.insert(0, str(SCRIPTS))
import recits  # noqa: E402
from schema_utils import execute_script  # noqa: E402


class RecitsTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.db = self.folder / "base.db"
        conn = sqlite3.connect(self.db)
        for name in ("schema.sql", "schema_v0150.sql"):
            execute_script(conn, (SCRIPTS / name).read_text(encoding="utf-8"))
        execute_script(conn, """
            INSERT INTO persons(id, full_name) VALUES (1, 'Raymond'), (2, 'Marguerite');
            INSERT INTO events(id, person_id, kind, date) VALUES (1, 1, 'mariage', '16 AUG 1579');
            INSERT INTO sources(id, label) VALUES (1, 'Bouillet');
            INSERT INTO readings(id, source_id, locator_value) VALUES (1, 1, 'p. 232');
        """)
        conn.commit()
        conn.close()

    def run_tool(self, *args):
        return subprocess.run(
            [sys.executable, "-X", "utf8", str(SCRIPTS / "recits.py"), str(self.db), *map(str, args)],
            capture_output=True, text=True, encoding="utf-8", env=dict(os.environ, GENEALOGIE_LANG="fr"))

    def ok(self, *args):
        result = self.run_tool(*args)
        self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout

    def read(self, *args):
        return json.loads(self.ok(*args, "--json"))

    def count(self, table):
        conn = sqlite3.connect(self.db)
        try:
            return conn.execute(f"SELECT COUNT(*) FROM {table}").fetchone()[0]
        finally:
            conn.close()

    def tell(self):
        self.ok("creer-lieu", "--nom", "Raulhac", "--type", "commune")
        self.ok("creer-lieu", "--nom", "Messilhac", "--type", "chateau", "--dans", 1, "--texte", "Bâti au XIVe.")
        self.ok("creer", "--titre", "Siège", "--type", "bataille", "--date", "1562")
        self.ok("creer", "--titre", "Héritage", "--type", "vente", "--date", "16 AUG 1579")
        self.ok("relier", "--recit", 1, "--lieu", 2)
        self.ok("relier", "--recit", 2, "--lieu", 2)
        self.ok("relier", "--recit", 2, "--personne", 2, "--role", "dame")
        self.ok("relier", "--recit", 2, "--evenement", 1)
        self.ok("relier", "--lieu", 2, "--personne", 1, "--role", "seigneur", "--date", "after:1579")
        self.ok("relier", "--lieu", 2, "--evenement", 1)

    def test_a_told_place_can_be_read_back(self):
        self.tell()
        self.ok("prouver", "occupation", 1, "--affirmation", "seigneur", "--certitude", "B", "--lecture", 1)
        place = self.read("lieu", 2)
        self.assertEqual((place["parent"], place["history"]), ("Raulhac", "Bâti au XIVe."))
        self.assertEqual([item["title"] for item in place["chronicle"]], ["Siège", "Héritage", "Raymond"])
        self.assertEqual(place["people"][0]["proofs"][0]["source"], "Bouillet")
        story = self.read("recit", 2)
        self.assertEqual(story["people"][0]["role"], "dame")
        self.assertEqual(story["chronicle"][0]["id"], 1)
        self.assertEqual(self.read("personne", 2)["chronicle"][0]["title"], "Héritage")
        for words in (["liste"], ["lieu", 2], ["recit", 2], ["personne", 1]):
            self.assertIn("n°", self.ok(*words))

    def test_gedcom_dates_sort_by_month_and_day(self):
        dates = ["NOV 1664", None, "08 SEP 1664", "1581", "ABT 1525", "1664-09-02"]
        ordered = [item["date"] for item in recits.by_date([{"date": date} for date in dates])]
        self.assertEqual(ordered, ["ABT 1525", "1581", "1664-09-02", "08 SEP 1664", "NOV 1664", None])

    def test_every_change_is_logged(self):
        self.tell()
        self.assertEqual(self.count("research_log"), 10)

    def test_wrong_requests_write_nothing(self):
        self.tell()
        log = self.count("research_log")
        (self.folder.parent / "outside.jpg").touch()
        self.addCleanup((self.folder.parent / "outside.jpg").unlink)
        for words in (
            ["creer-lieu", "--nom", "X", "--type", "soucoupe"],
            ["creer-lieu", "--nom", "X", "--lat", "45"],
            ["creer-lieu", "--nom", " "],
            ["modifier-lieu", 1, "--dans", 2],
            ["modifier-lieu", 1],
            ["modifier", 1, "--dans", 1],
            ["relier", "--recit", 1],
            ["relier", "--recit", 1, "--lieu", 2, "--personne", 1],
            ["relier", "--recit", 1, "--lieu", 2],
            ["relier", "--recit", 1, "--personne", 99],
            ["relier", "--lieu", 2, "--personne", 2, "--role", "fantome"],
            ["prouver", "recit", 1, "--affirmation", "x", "--certitude", "A", "--source", 1],
            ["prouver", "recit", 1, "--affirmation", "x", "--certitude", "B"],
            ["illustrer", "lieu", 2, "--fichier", "../outside.jpg"],
            ["illustrer", "lieu", 2, "--fichier", r"\\server\share\view.jpg"],
            ["supprimer", "lieu", 2, "--motif", "x"],
        ):
            self.assertEqual(self.run_tool(*words).returncode, 1, words)
        self.assertEqual(self.count("research_log"), log)
        self.assertEqual(self.count("places"), 2)

    def test_change_and_delete_keep_a_copy(self):
        self.tell()
        self.ok("modifier", 1, "--titre", "Siège du château")
        self.assertEqual(self.read("recit", 1)["title"], "Siège du château")
        self.ok("supprimer", "recit", 2, "--motif", "doublon")
        self.assertEqual(self.count("story_people"), 0)
        copies = list((self.folder / "tmp").glob("*_avant-recits.db"))
        self.assertEqual(len(copies), 1)
        conn = sqlite3.connect(copies[0])
        self.assertEqual(conn.execute("SELECT COUNT(*) FROM stories").fetchone()[0], 2)
        conn.close()

    def test_image_and_long_text_come_from_files(self):
        self.tell()
        (self.folder / "vue.jpg").touch()
        (self.folder / "texte.txt").write_text("Premier.\n\nSecond.", encoding="utf-8")
        self.ok("illustrer", "lieu", 2, "--fichier", "vue.jpg", "--legende", "Façade")
        self.assertEqual(self.read("lieu", 2)["images"], [{"filename": "vue.jpg", "caption": "Façade"}])
        self.ok("modifier", 1, "--fichier-texte", self.folder / "texte.txt")
        self.assertEqual(self.read("recit", 1)["narrative"], "Premier.\n\nSecond.")

    def test_an_older_database_is_refused(self):
        conn = sqlite3.connect(self.db)
        conn.execute("DROP TABLE chronicle_evidence")
        conn.commit()
        conn.close()
        result = self.run_tool("liste")
        self.assertEqual(result.returncode, 1)
        self.assertIn("migrer7", result.stderr)


if __name__ == "__main__":
    unittest.main()
