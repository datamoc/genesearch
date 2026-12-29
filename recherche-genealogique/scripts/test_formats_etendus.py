#!/usr/bin/env python3
"""Tests aller-retour pour GEDCOM 7.0 (.ged/.gdz), Gramps XML (.gramps/.xml/.gpkg) et CSV d'arbres."""
import gzip
import hashlib
import io
import sqlite3
import sys
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path

SCRIPTS = Path(__file__).parent
sys.path.insert(0, str(SCRIPTS))

import csv_export  # noqa: E402
import csv_import  # noqa: E402
import gedcom7_export  # noqa: E402
import gedcom7_import  # noqa: E402
import gramps_export  # noqa: E402
import gramps_import  # noqa: E402
from test_claims import create_old_db  # noqa: E402

SCHEMA = (SCRIPTS / "schema.sql").read_text(encoding="utf-8")


def _creer_base_demo(path: Path) -> None:
    conn = sqlite3.connect(str(path))
    try:
        conn.executescript(SCHEMA)
        conn.execute(
            "INSERT INTO sources(id, label, reference, url, consulted) VALUES (1, 'AD12 Rodez BMS', '4E 123', 'https://example.org', '2026-01-01')"
        )
        conn.executemany(
            "INSERT INTO persons(id, full_name, given_names, surname, sex, notes) VALUES (?,?,?,?,?,?)",
            [
                (1, "Jean MARTIN", "Jean", "MARTIN", "M", "Note ligne 1\n@Note arobase"),
                (2, "Marie DUPONT", "Marie", "DUPONT", "F", None),
                (3, "Pierre MARTIN", "Pierre", "MARTIN", "M", None),
                (4, "Léa RECENTE", "Léa", "RECENTE", "F", None),
            ],
        )
        conn.executemany(
            "INSERT INTO events(id, person_id, kind, date, place, details) VALUES (?,?,?,?,?,?)",
            [
                (1, 1, "naissance", "1850-03-12", "Rodez, Aveyron", None),
                (2, 1, "décès", "1920-11-01", "Rodez, Aveyron", None),
                (3, 1, "profession", "1880", "Rodez", "Menuisier"),
                (4, 2, "naissance", "1854-07-05", "Espalion, Aveyron", None),
                (5, 3, "naissance", "1881-02-10", "Rodez, Aveyron", None),
                (6, 4, "naissance", "2005-06-15", "Paris", None),
                (7, 1, "mariage", "1878-05-20", "Rodez, Aveyron", None),
                (8, 2, "mariage", "1878-05-20", "Rodez, Aveyron", None),
            ],
        )
        conn.executemany(
            "INSERT INTO relations(id, person_a, person_b, kind) VALUES (?,?,?,?)",
            [
                (1, 1, 2, "époux"),
                (2, 1, 3, "parent"),
                (3, 2, 3, "parent"),
            ],
        )
        conn.execute(
            "INSERT INTO evidence(claim, event_id, source_id, certainty, reader, notes) VALUES (?,?,?,?,?,?)",
            ("Naissance de Jean MARTIN", 1, 1, "A", "assistant IA", "acte lu"),
        )
        conn.execute("INSERT INTO parametres(cle, valeur) VALUES ('racine_person_id', '3')")
        conn.commit()
    finally:
        conn.close()


class FormatsEtendusTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)
        self.db = self.dir / "source.db"
        _creer_base_demo(self.db)

    def tearDown(self):
        self.tmp.cleanup()

    def test_gedcom7_aller_retour_complet_et_masquage(self):
        ged = self.dir / "export.ged"
        self.assertEqual(gedcom7_export.main([str(self.db), str(ged), "--complet"]), 0)
        text = ged.read_text(encoding="utf-8")
        self.assertIn("2 VERS 7.0", text)
        self.assertNotIn(" CONC ", text)
        self.assertIn("@@Note arobase", text)
        self.assertNotIn("Léa RECENTE", text)
        self.assertNotIn("RECENTE", text)

        db2 = self.dir / "reimport_g7.db"
        self.assertEqual(gedcom7_import.main([str(ged), str(db2), "--restaurer"]), 0)
        conn = sqlite3.connect(str(db2))
        try:
            self.assertEqual(conn.execute("SELECT COUNT(*) FROM persons").fetchone()[0], 4)
            self.assertEqual(conn.execute("SELECT COUNT(*) FROM relations WHERE kind='parent'").fetchone()[0], 2)
            self.assertEqual(conn.execute("SELECT COUNT(*) FROM relations WHERE kind='époux'").fetchone()[0], 1)
            cert_a = conn.execute("SELECT COUNT(*) FROM evidence WHERE certainty='A'").fetchone()[0]
            self.assertEqual(cert_a, 1)
            note = conn.execute("SELECT notes FROM persons WHERE surname='MARTIN' AND given_names='Jean'").fetchone()[0]
            self.assertIn("@Note arobase", note)
        finally:
            conn.close()

    def test_gedcom7_gdz_aller_retour(self):
        gdz = self.dir / "export.gdz"
        self.assertEqual(gedcom7_export.main([str(self.db), str(gdz)]), 0)
        with zipfile.ZipFile(gdz, "r") as zf:
            self.assertIn("gedcom.ged", zf.namelist())
        db2 = self.dir / "reimport_gdz.db"
        self.assertEqual(gedcom7_import.main([str(gdz), str(db2)]), 0)
        conn = sqlite3.connect(str(db2))
        try:
            self.assertEqual(conn.execute("SELECT COUNT(*) FROM persons").fetchone()[0], 4)
            self.assertEqual(conn.execute("SELECT COUNT(*) FROM evidence WHERE certainty='A'").fetchone()[0], 0)
        finally:
            conn.close()

    def test_gramps_aller_retour_et_gpkg(self):
        gr = self.dir / "export.gramps"
        self.assertEqual(gramps_export.main([str(self.db), str(gr), "--complet"]), 0)
        xml_text = gzip.decompress(gr.read_bytes()).decode("utf-8")
        self.assertIn("http://gramps-project.org/xml/1.7.1/", xml_text)
        self.assertNotIn("Léa RECENTE", xml_text)

        db2 = self.dir / "reimport_gramps.db"
        self.assertEqual(gramps_import.main([str(gr), str(db2)]), 0)
        conn = sqlite3.connect(str(db2))
        try:
            self.assertEqual(conn.execute("SELECT COUNT(*) FROM persons").fetchone()[0], 4)
            self.assertEqual(conn.execute("SELECT COUNT(*) FROM relations WHERE kind='parent'").fetchone()[0], 2)
            self.assertEqual(conn.execute("SELECT COUNT(*) FROM relations WHERE kind='époux'").fetchone()[0], 1)
            self.assertEqual(conn.execute("SELECT COUNT(*) FROM evidence WHERE certainty='B'").fetchone()[0],
                             conn.execute("SELECT COUNT(*) FROM evidence").fetchone()[0])
        finally:
            conn.close()

        # Vérifie aussi l'import d'un paquet .gpkg contenant data.gramps
        gpkg = self.dir / "export.gpkg"
        raw_gr = gr.read_bytes()
        with tarfile.open(gpkg, "w:gz") as tf:
            info = tarfile.TarInfo("data.gramps")
            info.size = len(raw_gr)
            tf.addfile(info, io.BytesIO(raw_gr))
        db3 = self.dir / "reimport_gpkg.db"
        self.assertEqual(gramps_import.main([str(gpkg), str(db3)]), 0)
        conn = sqlite3.connect(str(db3))
        try:
            self.assertEqual(conn.execute("SELECT COUNT(*) FROM persons").fetchone()[0], 4)
        finally:
            conn.close()

    def test_csv_aller_retour_virgule_et_point_virgule(self):
        csv_file = self.dir / "arbre.csv"
        self.assertEqual(csv_export.main([str(self.db), str(csv_file), "--separateur", ";"]), 0)
        text = csv_file.read_text(encoding="utf-8")
        self.assertIn(";", text.splitlines()[0])
        self.assertNotIn("Léa RECENTE", text)

        db2 = self.dir / "reimport_csv.db"
        self.assertEqual(csv_import.main([str(csv_file), str(db2)]), 0)
        conn = sqlite3.connect(str(db2))
        try:
            self.assertEqual(conn.execute("SELECT COUNT(*) FROM persons").fetchone()[0], 4)
            self.assertEqual(conn.execute("SELECT COUNT(*) FROM relations WHERE kind='parent'").fetchone()[0], 2)
            self.assertEqual(conn.execute("SELECT COUNT(*) FROM relations WHERE kind='époux'").fetchone()[0], 1)
            occu = conn.execute("SELECT details FROM events WHERE kind='profession'").fetchone()[0]
            self.assertEqual(occu, "Menuisier")
        finally:
            conn.close()


    def _cases_import(self):
        return (
            ("csv", csv_export, csv_import),
            ("ged", gedcom7_export, gedcom7_import),
            ("gramps", gramps_export, gramps_import),
        )

    def test_imports_refusent_base_ancienne_sans_ecrire(self):
        for suffix, exporter, importer in self._cases_import():
            with self.subTest(format=suffix):
                source = self.dir / ("ajout." + suffix)
                self.assertEqual(exporter.main([str(self.db), str(source)]), 0)
                target = self.dir / ("ancienne_" + suffix + ".db")
                create_old_db(target)
                before = hashlib.sha256(target.read_bytes()).hexdigest()
                result = importer.main([str(source), str(target), "--ajouter"])
                self.assertEqual(result, 2)
                after = hashlib.sha256(target.read_bytes()).hexdigest()
                self.assertEqual(after, before)

    def test_imports_ajoutent_base_courante(self):
        for suffix, exporter, importer in self._cases_import():
            with self.subTest(format=suffix):
                source = self.dir / ("courant." + suffix)
                self.assertEqual(exporter.main([str(self.db), str(source)]), 0)
                target = self.dir / ("courante_" + suffix + ".db")
                _creer_base_demo(target)
                result = importer.main([str(source), str(target), "--ajouter"])
                self.assertEqual(result, 0)
                conn = sqlite3.connect(str(target))
                try:
                    self.assertGreater(
                        conn.execute("SELECT COUNT(*) FROM persons").fetchone()[0], 4
                    )
                finally:
                    conn.close()


if __name__ == "__main__":
    unittest.main()
