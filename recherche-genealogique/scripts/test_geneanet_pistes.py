#!/usr/bin/env python3
"""Synthetic tests for geneanet_pistes; no network and no real family data."""
import contextlib
import hashlib
import io
import json
import sqlite3
import tempfile
import unittest
from datetime import date
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

import export_compare as ec
import geneanet_pistes as gp


def person(identifier, name, given, surname, born=None, place="Thérondels, Aveyron", death=None):
    result = ec.Person(name, given, surname, id=identifier)
    if born is not None:
        result.events.append(ec.Event("naissance", str(born), place))
    if death is not None:
        result.events.append(ec.Event("décès", str(death), place))
    return result


class GeneanetPistesTests(unittest.TestCase):
    def test_url_contains_source_values_and_encodes_place(self):
        subject = person(1, "Jean Pierre DURAND", "Jean Pierre", "DURAND", 1750)
        url = gp.generator_url(subject)
        self.assertIsNotNone(url)
        query = parse_qs(urlsplit(url).query)
        self.assertEqual(query["nom"], ["DURAND"])
        self.assertEqual(query["prenom"], ["Jean Pierre"])
        self.assertEqual(query["place__0__"], ["Thérondels"])
        self.assertEqual(query["go"], ["1"])

    def test_frontier_root_and_privacy_filter(self):
        ancestor = person(1, "Ancêtre EXEMPLE", "Ancêtre", "EXEMPLE", 1700)
        parent = person(2, "Parent EXEMPLE", "Parent", "EXEMPLE", 1750)
        root = person(3, "Racine EXEMPLE", "Racine", "EXEMPLE", 1800)
        living = person(4, "Vivant EXEMPLE", "Vivant", "EXEMPLE", 2000)
        unknown = person(5, "Inconnu EXEMPLE", "Inconnu", "EXEMPLE")
        report = gp.build_leads(
            [ancestor, parent, root, living, unknown], {(1, 2), (2, 3)},
            root="3", today=date(2026, 12, 23), limit=20,
        )
        self.assertEqual(report["total"], 1)
        self.assertEqual(report["leads"][0]["id"], 1)
        self.assertEqual(report["leads"][0]["generation"], 2)

    def test_death_date_allows_recent_deceased_but_unknown_does_not(self):
        recent = person(1, "Récent EXEMPLE", "Récent", "EXEMPLE", 1950, death=2020)
        unknown = person(2, "Inconnu EXEMPLE", "Inconnu", "EXEMPLE")
        today = date(2026, 12, 23)
        self.assertFalse(gp.probably_living(recent, today))
        self.assertTrue(gp.probably_living(unknown, today))

    def test_archive_hints_use_the_recorded_department(self):
        aveyron = person(1, "A EXEMPLE", "A", "EXEMPLE", 1800, "Thérondels, Aveyron")
        moselle = person(2, "M EXEMPLE", "M", "EXEMPLE", 1800, "Volmunster, Moselle")
        cantal = person(3, "C EXEMPLE", "C", "EXEMPLE", 1800, "Paulhenc, Cantal")
        self.assertIn("Aveyron", gp.archive_hint(aveyron))
        self.assertIn("Moselle", gp.archive_hint(moselle))
        self.assertIn("Cantal", gp.archive_hint(cantal))

    def test_cli_writes_only_requested_json_and_preserves_db(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            db_path = root / "synthetic.db"
            json_path = root / "leads.json"
            conn = sqlite3.connect(db_path)
            conn.executescript("""
                CREATE TABLE persons (id INTEGER PRIMARY KEY, gedcom_id TEXT, full_name TEXT,
                    given_names TEXT, surname TEXT, sex TEXT, notes TEXT);
                CREATE TABLE events (id INTEGER PRIMARY KEY, person_id INTEGER, kind TEXT, date TEXT, place TEXT);
                CREATE TABLE relations (id INTEGER PRIMARY KEY, person_a INTEGER, person_b INTEGER, kind TEXT);
            """)
            conn.execute("INSERT INTO persons VALUES (1,NULL,'Jean EXEMPLE','Jean','EXEMPLE',NULL,NULL)")
            conn.execute("INSERT INTO events(person_id,kind,date,place) VALUES (1,'naissance','1750','Thérondels, Aveyron')")
            conn.commit()
            conn.close()
            before = hashlib.sha256(db_path.read_bytes()).hexdigest()
            with contextlib.redirect_stdout(io.StringIO()):
                status = gp.main([str(db_path), "--json", str(json_path)])
            after = hashlib.sha256(db_path.read_bytes()).hexdigest()
            self.assertEqual(status, 0)
            self.assertEqual(before, after)
            report = json.loads(json_path.read_text(encoding="utf-8"))
            self.assertEqual(report["total"], 1)
            self.assertEqual(report["leads"][0]["id"], 1)


if __name__ == "__main__":
    unittest.main()
