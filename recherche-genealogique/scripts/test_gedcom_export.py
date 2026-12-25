#!/usr/bin/env python3
"""Tests for gedcom_export.py — synthetic data only, no real names.

Covers: default export (unchanged), --complet (SOUR records, QUAY mapping,
PAGE, CONT wrapping, EVEN/TYPE fallback, details NOTE, birth_name NICK,
gedcom_id), living-person masking and its --vivants opt-out, --journal records.
"""
import sqlite3
import sys
import tempfile
import unittest
from datetime import date
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import i18n  # noqa: E402
from i18n import tr  # noqa: E402
import gedcom_export as ge  # noqa: E402

SCHEMA = """
CREATE TABLE persons (id INTEGER PRIMARY KEY, gedcom_id TEXT, full_name TEXT,
                      given_names TEXT, surname TEXT, birth_name TEXT, sex TEXT, notes TEXT);
CREATE TABLE events (id INTEGER PRIMARY KEY, person_id INTEGER, kind TEXT,
                     date TEXT, place TEXT, details TEXT);
CREATE TABLE relations (id INTEGER PRIMARY KEY, person_a INTEGER, person_b INTEGER, kind TEXT);
CREATE TABLE sources (id INTEGER PRIMARY KEY, label TEXT, url TEXT, reference TEXT,
                      local_file TEXT, consulted TEXT);
CREATE TABLE evidence (id INTEGER PRIMARY KEY, claim TEXT, event_id INTEGER, relation_id INTEGER,
                       source_id INTEGER, certainty TEXT, reader TEXT, notes TEXT);
CREATE TABLE research_log (id INTEGER PRIMARY KEY, searched_on TEXT, base TEXT, query TEXT,
                           period TEXT, result TEXT, next_step TEXT);
CREATE TABLE help_requests (id INTEGER PRIMARY KEY, asked_on TEXT, request TEXT,
                            answer TEXT, status TEXT);
"""

YOUNG_YEAR = date.today().year - 30  # born 30 years ago, no death -> probably living


def build_db(path: Path) -> None:
    conn = sqlite3.connect(path)
    conn.executescript(SCHEMA)
    # Persons: 1 = deceased ancestor, 2 = spouse, 3 = their child (dead),
    # 4 = probably living (born YOUNG_YEAR, no death), 5 = undated, child of 4.
    conn.executemany(
        "INSERT INTO persons VALUES (?,?,?,?,?,?,?,?)",
        [
            (1, "I001", "Alfred Fictif", "Alfred", "Fictif", None, "M",
             "Ancêtre de test, arrière-grand-père de Délia Fictif."),
            (2, None, "Firmin Fictif", "Firmin", "Fictif", "Firmin Fictif-bis", "F", None),
            (3, "I003", "Célestin Fictif", "Célestin", "Fictif", None, "M", None),
            (4, None, "Délia Fictif", "Délia", "Fictif", None, "F", None),
            (5, None, "Édouard Fictif", "Édouard", "Fictif", None, "F",
             "Fils de Délia Fictif, personne vivante."),
        ])
    conn.executemany(
        "INSERT INTO events VALUES (?,?,?,?,?,?)",
        [
            (1, 1, "naissance", "1850", "Paris", None),
            (2, 1, "décès", "1920", "Lyon", None),
            (3, 1, "profession", "1880", None, "métier fictif"),
            (4, 1, "testament", "1910", "Paris", "Chez le notaire"),  # unknown kind
            (5, 1, "résidence", None, None, "mot " * 80),  # details étendus -> CONT
            (6, 2, "naissance", "1855", "Paris", None),
            (7, 2, "décès", "1930", "Lyon", None),
            (8, 3, "naissance", "1880", "Lyon", None),
            (9, 3, "décès", "1950", "Lyon", None),
            (10, 4, "naissance", str(YOUNG_YEAR), "Lyon", None),  # living
            (11, 1, "mariage", "1875", "Paris", None),
            (12, 1, "résidence", None, None, "x" * 300),  # unbreakable token > limit
        ])
    conn.executemany(
        "INSERT INTO relations VALUES (?,?,?,?)",
        [
            (1, 1, 2, "époux"),
            (2, 1, 3, "parent"),
            (3, 2, 3, "parent"),
            (4, 4, 5, "parent"),  # 5 undated, linked to living 4
        ])
    conn.executemany(
        "INSERT INTO sources VALUES (?,?,?,?,?,?)",
        [
            (1, "État civil de Paris", "https://exemple.invalid/ark:/123",
             "Acte de naissance n° 42", "travail/sources/paris_42.jpg", "2026-01-01"),
            (2, "Registre paroissial de Lyon", None, "BMS 1875, vue 12/340", None, None),
        ])
    conn.executemany(
        "INSERT INTO evidence VALUES (?,?,?,?,?,?,?,?)",
        [
            (1, "Naissance d'Alfred Fictif lue sur l'acte", 1, None, 1, "A", "lecteur1", "transcription fidele"),
            (2, "Décès déduit du registre", 2, None, 2, "B", None, None),
            (3, "Profession incertaine", 3, None, None, "C", None, "sans source"),
            (4, "Mariage des époux", 11, None, 2, "A", None, None),
            (5, "Lien de parenté", None, 2, 1, "B", None, None),
        ])
    conn.execute(
        "INSERT INTO research_log VALUES (1,'2026-01-02','AD75','etat civil Paris','1850','acte trouve','rien')")
    conn.execute(
        "INSERT INTO help_requests VALUES (1,'2026-01-03','lire acte difficile','vue 42','ouverte')")
    conn.commit()
    conn.close()


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def block(ged: str, xref: str) -> str:
    """Lines of the record starting with `0 <xref>@`."""
    lines, capture = ged.splitlines(), False
    out = []
    for line in lines:
        if line.startswith("0 "):
            capture = line.startswith(f"0 {xref}")
        if capture:
            out.append(line)
    return "\n".join(out)


class GedcomExportTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        cls.dir = Path(cls.tmp.name)
        cls.db = cls.dir / "test.db"
        build_db(cls.db)
        cls.conn = sqlite3.connect(cls.db)
        cls.conn.row_factory = sqlite3.Row

    @classmethod
    def tearDownClass(cls):
        cls.conn.close()
        cls.tmp.cleanup()

    def setUp(self):
        # Other test modules change the global locale; force a deterministic
        # language before each test so assertions on tr() messages hold.
        i18n.set_language("en")

    def out(self, name: str) -> Path:
        return self.dir / name

    # --- default export (unchanged behaviour) ---
    def test_simple_export(self):
        out = self.out("simple.ged")
        persons, fams = ge.export_simple(self.conn, out)
        ged = read(out)
        self.assertEqual(persons, 5)
        self.assertIn("0 @I1@ INDI", ged)
        self.assertIn("1 NAME Alfred /Fictif/", ged)
        self.assertIn("1 BIRT", ged)
        self.assertIn("2 DATE 1850", ged)
        self.assertIn("0 @F1@ FAM", ged)
        self.assertIn("1 HUSB @I1@", ged)
        self.assertIn("1 WIFE @I2@", ged)
        self.assertIn("1 CHIL @I3@", ged)
        self.assertIn("1 MARR", ged)
        self.assertIn("1 FAMS @F1@", ged)
        self.assertIn("1 FAMC @F1@", ged)
        self.assertTrue(ged.rstrip().endswith("0 TRLR"))
        # unknown kinds are dropped in simple mode
        self.assertNotIn("testament", ged)
        self.assertNotIn("SOUR", ged.replace("1 SOUR recherche-genealogique", ""))

    # --- full export: structure ---
    def complet(self, name="complet.ged", mask=True, journal=False):
        out = self.out(name)
        stats = ge.export_complet(self.conn, self.db, out, mask=mask, journal=journal)
        return read(out), stats

    def test_complet_sources_and_quay(self):
        ged, stats = self.complet()
        self.assertIn("0 @S1@ SOUR", ged)
        self.assertIn("1 TITL État civil de Paris", ged)
        self.assertIn("1 ABBR Acte de naissance n° 42", ged)
        self.assertIn("1 OBJE", ged)
        self.assertIn("2 FILE travail/sources/paris_42.jpg", ged)
        # QUAY mapping A->3, B->2, C->1
        self.assertIn("3 QUAY 3", ged)  # evidence 1 (A) on BIRT of person 1
        self.assertIn("3 QUAY 2", ged)  # evidence 2 (B) on DEAT
        # evidence 3 (C) has no source: certainty kept in the NOTE text
        self.assertIn("3 NOTE level C", ged)
        self.assertIn("Profession incertaine", ged)
        self.assertIn("2 PAGE Acte de naissance n° 42", ged)
        self.assertGreaterEqual(stats["citations"], 5)
        self.assertEqual(stats["sources"], 2)

    def test_complet_event_kinds_and_details(self):
        ged, _ = self.complet()
        b1 = block(ged, "@I001@")
        self.assertIn("1 OCCU", b1)
        self.assertIn("2 NOTE métier fictif", b1)  # details as NOTE
        self.assertIn("1 EVEN", b1)            # unknown kind fallback
        self.assertIn("2 TYPE testament", b1)
        self.assertIn("2 PLAC Paris", b1)
        # details étendus wrapped with CONT, no line over the GEDCOM 255-char limit,
        # even for an unbreakable token over the wrap width
        cont = [l for l in b1.splitlines() if " CONT " in l]
        self.assertTrue(cont)
        for line in ged.splitlines():
            self.assertLessEqual(len(line), 255)
        reconstruit = "".join(l.split(" ", 2)[2] for l in b1.splitlines()
                              if l.startswith(("2 NOTE x", "3 CONT x")))
        self.assertIn("x" * 300, reconstruit)

    def test_complet_birth_name_and_gedcom_id(self):
        ged, _ = self.complet()
        b2 = block(ged, "@I2@")
        self.assertIn("2 NICK Firmin Fictif-bis", b2)
        # person 1 keeps its original gedcom_id
        self.assertIn("0 @I001@ INDI", ged)
        b1 = block(ged, "@I001@")
        self.assertIn("1 NAME Alfred /Fictif/", b1)
        # person 2 has no gedcom_id -> synthetic @I2@
        self.assertIn("0 @I2@ INDI", ged)

    def test_complet_relation_proofs_on_family(self):
        ged, _ = self.complet()
        fam = block(ged, "@F1@")
        self.assertIn("1 SOUR @S1@", fam)  # relation proof (evidence 5) at level 1
        self.assertIn("2 QUAY 2", fam)
        self.assertIn("1 MARR", fam)
        self.assertIn("2 SOUR @S2@", fam)  # marriage proof at level 2
        self.assertIn("3 QUAY 3", fam)

    # --- masking of probably living people ---
    def test_masking_living_default(self):
        ged, stats = self.complet(mask=True)
        self.assertEqual(stats["masked"], 2)  # persons 4 and 5
        b4 = block(ged, "@I4@")
        self.assertIn(f"1 NAME {tr('exp.masked.name')}", b4)
        self.assertNotIn("Délia", b4)
        self.assertNotIn("DATE", b4)
        self.assertNotIn("FAMS", b4)
        self.assertNotIn("FAMC", b4)
        # undated person 5 linked to a living person is masked too
        b5 = block(ged, "@I5@")
        self.assertIn(tr("exp.masked.name"), b5)
        # note of a masked person is dropped entirely
        self.assertNotIn("Fille de", ged)
        # note of person 1 mentions the living person -> masked marker
        b1 = block(ged, "@I001@")
        self.assertIn(tr("exp.masked.note"), b1)
        self.assertNotIn("arrière-grand-père", b1)
        # living names nowhere in the file
        self.assertNotIn("Délia Fictif", ged)
        self.assertNotIn("Édouard Fictif", ged)
        # family of 4+5 disappears entirely (all members masked)
        self.assertNotIn("@F2@", ged)
        # deceased people are untouched
        self.assertIn("1 NAME Alfred /Fictif/", ged)

    def test_vivants_disables_masking(self):
        ged, stats = self.complet(name="vivants.ged", mask=False)
        self.assertEqual(stats["masked"], 0)
        self.assertIn("1 NAME Délia /Fictif/", ged)
        self.assertIn(f"2 DATE {YOUNG_YEAR}", ged)
        self.assertIn("1 NAME Édouard /Fictif/", ged)

    def test_journal_option(self):
        ged, stats = self.complet(name="journal.ged", journal=True)
        self.assertIn("0 @L1@ _LOG", ged)
        self.assertIn("1 DATE 2026-01-02", ged)
        self.assertIn("AD75", ged)
        self.assertIn("0 @H1@ _HELP", ged)
        self.assertEqual(stats["journal"], 2)
        # without the option, no log records
        ged2, stats2 = self.complet(name="nojournal.ged")
        self.assertNotIn("_LOG", ged2)
        self.assertEqual(stats2["journal"], 0)


if __name__ == "__main__":
    unittest.main()
