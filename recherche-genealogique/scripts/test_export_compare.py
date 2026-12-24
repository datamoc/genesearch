#!/usr/bin/env python3
"""Unit tests for export_compare; all people and records are synthetic."""
import contextlib
import hashlib
import io
import json
import sqlite3
import tempfile
import unittest
from pathlib import Path

import export_compare as ec


GW = """encoding: utf-8
gwplus

fam DURAND Jean +10/5/1750 #mp Paris #ms Registre_paroissial MARTIN Marie
fevt
#marr 10/5/1750 #p Paris #s Registre_paroissial
end fevt
beg
- h Pierre 12/6/1751 #bp Paris #bs Acte_naissance
end

pevt DURAND Jean
#birt 1/1/1720 #p Paris #s Registre_paroissial
#deat 1/1/1790 #dp Paris #ds Registre_paroissial
end pevt

pevt MARTIN Marie
#birt 2/2/1722 #p Paris #s Registre_paroissial
end pevt

pevt DURAND Pierre
#birt 12/6/1751 #p Paris #s Acte_naissance
end pevt
"""


def person(identifier, full_name, given, surname, birth=None, place="Paris"):
    result = ec.Person(full_name, given, surname, id=identifier)
    if birth:
        result.events.append(ec.Event("naissance", str(birth), place, "test"))
    return result


class ExportCompareTests(unittest.TestCase):
    def parse(self, text=GW):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "synthetic.gw"
            path.write_text(text, encoding="utf-8")
            return ec.parse_geneweb(path)

    def test_normalization_and_occurrence(self):
        self.assertEqual(ec.normalize_name(" Jean-Pierre_Example.2 "), "jeanpierreexample")
        self.assertEqual(ec.normalize_place("Fictifalpha,_Fictifdepartement,_France"), "fictifalpha")
        self.assertEqual(ec.year_of("~1758"), 1758)

    def test_parse_family_parents_child_and_sources(self):
        data = self.parse()
        self.assertEqual(len(data.families), 1)
        family = data.families[0]
        self.assertEqual(family.father.full_name, "Jean DURAND")
        self.assertEqual(family.mother.full_name, "Marie MARTIN")
        self.assertEqual(len(family.children), 1)
        self.assertEqual(family.children[0].full_name, "Pierre DURAND")
        self.assertEqual(ec.year_of(family.children[0].events[0].date), 1751)
        self.assertEqual(family.source, "Registre paroissial")
        self.assertEqual(ec.year_of(family.father.events[0].date), 1720)

    def test_compound_surnames_and_explicit_child_surname(self):
        text = """encoding: utf-8
fam FICTIF Marie +20/7/1872 #mp Fictifalpha EXEMPLE Michel
fevt
#marr 20/7/1872 #p Fictifalpha
end fevt
beg
- f Amélie EXEMPLE 1/9/1880 3/3/1899 #dp Fictifgamma
end
pevt FICTIF Marie
#birt 31/12/1848 #p Fictifalpha
end pevt
pevt EXEMPLE Michel
#birt 2/4/1833 #p Fictifalpha
end pevt
pevt EXEMPLE Amélie
#birt 1/9/1880 #p Fictifalpha
end pevt
fam ALPHA_BETA Guillaume +27/6/1758 #mp Fictifbeta GAMMA Marie
fevt
#marr 27/6/1758 #p Fictifbeta
end fevt
beg
- f Catherine 22/5/1782 #bp Fictifdelta
end
pevt ALPHA_BETA Guillaume
#birt ~1738
end pevt
pevt ALPHA_BETA Catherine
#birt 22/5/1782 #p Fictifdelta
end pevt
pevt GAMMA Marie
#birt ~1740
end pevt
"""
        data = self.parse(text)
        self.assertEqual(data.families[0].father.full_name, "Marie FICTIF")
        self.assertEqual(data.families[0].mother.full_name, "Michel EXEMPLE")
        self.assertEqual(data.families[0].children[0].full_name, "Amélie EXEMPLE")
        self.assertEqual(data.families[1].father.full_name, "Guillaume ALPHA BETA")
        self.assertEqual(data.families[1].children[0].full_name, "Catherine ALPHA BETA")

    def test_name_alone_is_insufficient(self):
        external = person(None, "Jean DURAND", "Jean", "DURAND")
        internal = person(1, "Jean DURAND", "Jean", "DURAND")
        result = ec.match_person(external, {ec.name_key(internal): [internal]})
        self.assertEqual(result.status, "insufficient")

    def test_name_plus_year_is_a_reviewable_match(self):
        external = person(None, "Jean DURAND", "Jean", "DURAND", 1720)
        internal = person(1, "Jean DURAND", "Jean", "DURAND", 1720)
        result = ec.match_person(external, {ec.name_key(internal): [internal]})
        self.assertEqual(result.status, "matched")
        self.assertEqual(result.person.id, 1)
        self.assertIn("naissance:1720", result.basis)

    def test_conflicting_year_is_not_matched(self):
        external = person(None, "Jean DURAND", "Jean", "DURAND", 1720)
        internal = person(1, "Jean DURAND", "Jean", "DURAND", 1800)
        result = ec.match_person(external, {ec.name_key(internal): [internal]})
        self.assertEqual(result.status, "conflict")

    def test_homonyms_remain_ambiguous(self):
        external = person(None, "Jean DURAND", "Jean", "DURAND", 1720)
        first = person(1, "Jean DURAND", "Jean", "DURAND", 1720)
        second = person(2, "Jean DURAND", "Jean", "DURAND", 1720)
        result = ec.match_person(external, {ec.name_key(first): [first, second]})
        self.assertEqual(result.status, "ambiguous")

    def test_compare_proposes_only_missing_links(self):
        data = self.parse()
        jean = person(1, "Jean DURAND", "Jean", "DURAND", 1720)
        marie = person(2, "Marie MARTIN", "Marie", "MARTIN", 1722)
        pierre = person(3, "Pierre DURAND", "Pierre", "DURAND", 1751)
        # Add the same marriage event used by the GeneWeb family to both parents.
        for parent in (jean, marie):
            parent.events.append(ec.Event("mariage", "10/5/1750", "Paris", "test"))
        report = ec.compare(data, [jean, marie, pierre], set(), set())
        kinds = {(c["kind"], c["person_a"], c["person_b"]) for c in report["candidates"]}
        self.assertIn(("parent", 1, 3), kinds)
        self.assertIn(("parent", 2, 3), kinds)
        self.assertIn(("époux", 1, 2), kinds)
        # Existing links are reported as already present, not proposed again.
        report_existing = ec.compare(data, [jean, marie, pierre], {(1, 3), (2, 3)}, {(1, 2)})
        self.assertEqual(report_existing["candidates"], [])
        self.assertEqual(report_existing["already_present"], 3)
        duplicated = ec.GeneWebData(data.people, data.families * 2)
        report_duplicated = ec.compare(duplicated, [jean, marie, pierre], {(1, 3), (2, 3)}, {(1, 2)})
        self.assertEqual(report_duplicated["already_present"], 3)

    def test_skipped_details_are_serializable(self):
        external = person(None, "Jean DURAND", "Jean", "DURAND", 1720)
        first = person(1, "Jean DURAND", "Jean", "DURAND", 1720)
        second = person(2, "Jean DURAND", "Jean", "DURAND", 1720)
        data = ec.GeneWebData([], [ec.Family("famille test", external, None, None, [], "")])
        report = ec.compare(data, [first, second], set(), set())
        self.assertEqual(report["skipped"][0]["status"], "ambiguous")
        self.assertEqual(report["skipped"][0]["candidate_ids"], [1, 2])
        self.assertIn("skipped", json.dumps(report, ensure_ascii=False))

    def test_self_spouse_is_rejected(self):
        external = person(None, "Jean DURAND", "Jean", "DURAND", 1720)
        internal = person(1, "Jean DURAND", "Jean", "DURAND", 1720)
        data = ec.GeneWebData([], [ec.Family("famille test", external, external, None, [], "")])
        report = ec.compare(data, [internal], set(), set())
        self.assertEqual(report["candidates"], [])
        self.assertEqual(report["counts"]["conflict"], 1)

    def test_cli_is_read_only_and_writes_only_requested_json(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            db_path = root / "synthetic.db"
            gw_path = root / "synthetic.gw"
            json_path = root / "report.json"
            gw_path.write_text(GW, encoding="utf-8")
            conn = sqlite3.connect(db_path)
            conn.executescript("""
                CREATE TABLE persons (id INTEGER PRIMARY KEY, gedcom_id TEXT, full_name TEXT,
                    given_names TEXT, surname TEXT, sex TEXT, notes TEXT);
                CREATE TABLE events (id INTEGER PRIMARY KEY, person_id INTEGER, kind TEXT, date TEXT, place TEXT);
                CREATE TABLE relations (id INTEGER PRIMARY KEY, person_a INTEGER, person_b INTEGER, kind TEXT);
            """)
            for identifier, full, given, surname, year in (
                (1, "Jean DURAND", "Jean", "DURAND", 1720),
                (2, "Marie MARTIN", "Marie", "MARTIN", 1722),
                (3, "Pierre DURAND", "Pierre", "DURAND", 1751),
            ):
                conn.execute("INSERT INTO persons VALUES (?,?,?,?,?,?,?)", (identifier, None, full, given, surname, None, None))
                conn.execute("INSERT INTO events(person_id,kind,date,place) VALUES (?,?,?,?)", (identifier, "naissance", str(year), "Paris"))
                conn.execute("INSERT INTO events(person_id,kind,date,place) VALUES (?,?,?,?)", (identifier, "mariage", "10/5/1750", "Paris"))
            conn.commit()
            conn.close()
            before = hashlib.sha256(db_path.read_bytes()).hexdigest()
            with contextlib.redirect_stdout(io.StringIO()):
                status = ec.main([str(db_path), str(gw_path), "--json", str(json_path)])
            after = hashlib.sha256(db_path.read_bytes()).hexdigest()
            self.assertEqual(status, 0)
            self.assertEqual(before, after)
            self.assertTrue(json_path.exists())


if __name__ == "__main__":
    unittest.main()
