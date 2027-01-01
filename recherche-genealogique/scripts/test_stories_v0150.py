"""Tests for the v0.15.0 extension: places, shared stories and their proofs."""
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).parent
sys.path.insert(0, str(SCRIPTS))

from schema_utils import execute_script  # noqa: E402

V0140 = (SCRIPTS / "schema.sql").read_text(encoding="utf-8")
V0150 = (SCRIPTS / "schema_v0150.sql").read_text(encoding="utf-8")


def connect(path=":memory:"):
    conn = sqlite3.connect(str(path), isolation_level=None)
    conn.execute("PRAGMA foreign_keys = ON")
    return conn


def populate(conn):
    """Two people, one event, one source and its reading, as in a v0.14.0 base."""
    execute_script(conn, """
        INSERT INTO persons(id, full_name) VALUES (1, 'Raymond'), (2, 'Marguerite');
        INSERT INTO places(id, name) VALUES (1, 'Raulhac'), (2, 'Messilhac');
        INSERT INTO events(id, person_id, kind, date, place)
          VALUES (1, 1, 'mariage', '1579-08-16', 'Messilhac');
        INSERT INTO sources(id, label) VALUES (1, 'Bouillet');
        INSERT INTO readings(id, source_id, transcription) VALUES (1, 1, 'dame de Messilhac');
    """)


class SchemaTests(unittest.TestCase):
    def setUp(self):
        self.conn = connect()
        self.addCleanup(self.conn.close)
        execute_script(self.conn, V0140)
        populate(self.conn)
        execute_script(self.conn, V0150)
        self.conn.execute("INSERT INTO stories(id, title, kind) VALUES (1, 'Siège', 'bataille')")

    def refused(self, sql):
        with self.assertRaises(sqlite3.IntegrityError, msg=sql):
            self.conn.execute(sql)

    def rows(self, sql):
        return self.conn.execute(sql).fetchall()

    def test_story_is_shared_by_people_and_places(self):
        execute_script(self.conn, """
            INSERT INTO story_people(story_id, person_id, role)
              VALUES (1, 1, 'capitaine'), (1, 2, 'témoin');
            INSERT INTO story_places(story_id, place_id, role, position)
              VALUES (1, 1, 'départ', 0), (1, 2, 'principal', 1);
        """)
        self.assertEqual(self.rows(
            "SELECT person_id, role FROM chronique_personnes WHERE origine='recit' ORDER BY 1"),
            [(1, "capitaine"), (2, "témoin")])
        self.assertEqual(self.rows("SELECT place_id FROM chronique_lieux ORDER BY 1"), [(1,), (2,)])
        self.refused("INSERT INTO story_people(story_id, person_id, role) VALUES (1, 1, 'capitaine')")

    def test_place_chronicle_includes_linked_personal_events(self):
        self.assertEqual(self.rows("SELECT * FROM chronique_lieux"), [])
        self.conn.execute("UPDATE events SET place_id = 2 WHERE id = 1")
        self.assertEqual(self.rows("SELECT origine, titre, person_id FROM chronique_lieux"),
                         [("evenement", "Raymond", 1)])

    def test_proof_levels_need_their_support(self):
        insert = "INSERT INTO chronicle_evidence(claim, {c}certainty) VALUES ('x', {v}'{l}')"
        self.refused(insert.format(c="story_id, source_id, ", v="1, 1, ", l="A"))
        self.refused(insert.format(c="story_id, ", v="1, ", l="B"))
        self.refused(insert.format(c="", v="", l="C"))
        self.refused(insert.format(c="story_id, place_id, ", v="1, 1, ", l="C"))
        for columns, values, level in (("story_id, reading_id, ", "1, 1, ", "A"),
                                       ("place_id, source_id, ", "2, 1, ", "B"),
                                       ("story_id, ", "1, ", "C")):
            self.conn.execute(insert.format(c=columns, v=values, l=level))

    def test_vocabularies_are_closed_but_extensible(self):
        self.refused("INSERT INTO stories(title, kind) VALUES ('x', 'combat')")
        self.conn.execute("INSERT INTO story_kinds VALUES ('combat', 'Combat')")
        self.conn.execute("INSERT INTO stories(title, kind) VALUES ('x', 'combat')")
        self.refused("INSERT INTO place_details(place_id, kind) VALUES (1, 'palais')")
        self.refused("INSERT INTO person_places(person_id, place_id, role) VALUES (1, 1, 'roi')")

    def test_removing_a_person_or_place_never_silently_loses_a_story(self):
        execute_script(self.conn, """
            INSERT INTO story_people(story_id, person_id) VALUES (1, 2);
            INSERT INTO person_places(person_id, place_id, role) VALUES (2, 2, 'seigneur');
        """)
        self.refused("DELETE FROM persons WHERE id = 2")
        self.refused("DELETE FROM places WHERE id = 2")
        self.assertEqual(len(self.rows("SELECT * FROM story_people")), 1)

    def test_deleting_a_story_or_event_cleans_its_links_only(self):
        execute_script(self.conn, """
            INSERT INTO story_people(id, story_id, person_id) VALUES (1, 1, 1);
            INSERT INTO story_events(story_id, event_id) VALUES (1, 1);
            INSERT INTO chronicle_evidence(claim, story_person_id, certainty) VALUES ('x', 1, 'C');
            DELETE FROM events WHERE id = 1;
        """)
        self.assertEqual(self.rows("SELECT * FROM story_events"), [])
        self.assertEqual(len(self.rows("SELECT * FROM stories")), 1)
        self.conn.execute("DELETE FROM stories WHERE id = 1")
        self.assertEqual(self.rows("SELECT * FROM story_people"), [])
        self.assertEqual(self.rows("SELECT * FROM chronicle_evidence"), [])
        self.assertEqual(len(self.rows("SELECT * FROM persons")), 2)

    def test_schema_can_be_replayed(self):
        execute_script(self.conn, V0150)
        self.assertEqual(len(self.rows("SELECT * FROM stories")), 1)


class MigrationTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.folder = Path(temporary.name)
        self.db = self.folder / "base.db"
        conn = connect(self.db)
        execute_script(conn, V0140)
        populate(conn)
        conn.close()

    def run_script(self, script, *args):
        return subprocess.run(
            [sys.executable, "-X", "utf8", str(SCRIPTS / script), "--lang", "fr", *map(str, args)],
            capture_output=True, text=True, encoding="utf-8", timeout=60)

    def dump(self, path=None):
        conn = connect(path or self.db)
        try:
            return list(conn.iterdump())
        finally:
            conn.close()

    def objects(self, path):
        conn = connect(path)
        try:
            return set(conn.execute(
                "SELECT type, name, sql FROM sqlite_master WHERE name NOT LIKE '%\\_fts%' ESCAPE '\\'"))
        finally:
            conn.close()

    def test_dry_run_writes_nothing(self):
        before = self.dump()
        result = self.run_script("migrate_v0140_to_v0150.py", self.db, "--essai")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.dump(), before)
        self.assertEqual([p.name for p in self.folder.iterdir()], ["base.db"])

    def test_migration_keeps_every_row_and_backs_up(self):
        before = self.dump()
        backup = self.folder / "copie.db"
        result = self.run_script("migrate_v0140_to_v0150.py", self.db, "--backup", backup)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.dump(backup), before)
        self.assertEqual([line for line in before if line not in set(self.dump())], [])
        again = self.run_script("migrate_v0140_to_v0150.py", self.db)
        self.assertEqual(again.returncode, 0, again.stderr)

    def test_older_base_or_name_conflict_is_refused(self):
        conn = connect(self.db)
        conn.execute("CREATE TABLE stories (x)")
        conn.close()
        before = self.dump()
        self.assertEqual(self.run_script("migrate_v0140_to_v0150.py", self.db).returncode, 1)
        conn = connect(self.db)
        conn.execute("DROP TABLE stories")
        conn.execute("DELETE FROM schema_version WHERE version = '0.14.0'")
        conn.close()
        self.assertEqual(self.run_script("migrate_v0140_to_v0150.py", self.db).returncode, 1)
        self.assertNotIn("CREATE TABLE stories", "\n".join(self.dump()))
        self.assertIn("CREATE TABLE stories (x);", before)

    def test_new_base_equals_migrated_base(self):
        new = self.folder / "neuve.db"
        self.assertEqual(self.run_script("init_db.py", new).returncode, 0)
        self.assertEqual(self.run_script("migrate_v0140_to_v0150.py", self.db).returncode, 0)
        self.assertEqual(self.objects(new), self.objects(self.db))


if __name__ == "__main__":
    unittest.main()
