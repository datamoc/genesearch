#!/usr/bin/env python3
"""Tests du socle scripts/outils_communs.py (phase 0).

Usage : python scripts/test_outils_communs.py
Base jetable dans un dossier temporaire ; ne touche ni à arbre.db ni au
journal réel (chemins redirigés).
"""
import sqlite3
import sys
import tempfile
import time
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import outils_communs as oc

SCHEMA = """
CREATE TABLE persons (id INTEGER PRIMARY KEY, full_name TEXT, notes TEXT);
CREATE TABLE events (id INTEGER PRIMARY KEY, person_id INTEGER, kind TEXT,
                     date TEXT, place TEXT);
CREATE TABLE evidence (id INTEGER PRIMARY KEY, claim TEXT, event_id INTEGER,
                       relation_id INTEGER, source_id INTEGER, certainty TEXT,
                       notes TEXT);
CREATE TABLE parametres (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL);
CREATE TABLE media (id INTEGER PRIMARY KEY, source_id INTEGER, filename TEXT,
                    sha256 TEXT);
CREATE TABLE research_log (id INTEGER PRIMARY KEY, searched_on TEXT, base TEXT,
                           query TEXT, period TEXT, result TEXT, next_step TEXT);
"""


class BaseTemp:
    """Base jetable avec le schéma minimal."""

    def __init__(self):
        self.dossier = tempfile.TemporaryDirectory()
        self.base = Path(self.dossier.name) / "arbre.db"
        conn = sqlite3.connect(self.base)
        conn.executescript(SCHEMA)
        conn.commit()
        conn.close()

    def connexion(self):
        return sqlite3.connect(self.base)

    def close(self):
        self.dossier.cleanup()


class TestExtraireAnnee(unittest.TestCase):
    def test_cas(self):
        self.assertEqual(oc.extraire_annee("25 NOV 1731"), 1731)
        self.assertEqual(oc.extraire_annee("1900"), 1900)
        self.assertEqual(oc.extraire_annee("vers 1980"), 1980)
        self.assertEqual(oc.extraire_annee("1/1/1900"), 1900)
        self.assertEqual(oc.extraire_annee("1731 | 1758"), 1731)
        self.assertIsNone(oc.extraire_annee("12345"))
        self.assertIsNone(oc.extraire_annee(""))
        self.assertIsNone(oc.extraire_annee(None))
        self.assertIsNone(oc.extraire_annee("sans date"))


class TestPorteViePrivee(unittest.TestCase):
    """Miroir du test Rust the_privacy_gate_allows_a_proven_death_after_1900."""

    def setUp(self):
        self.tmp = BaseTemp()
        conn = self.tmp.connexion()
        conn.executescript(
            """
            INSERT INTO persons (id, full_name) VALUES
              (1, 'Anne ANCIENNE'), (3, 'Luc RECENT'), (4, 'Mort PROUVE'),
              (5, 'Mort NOTICE'), (6, 'Ne EN 1900'), (7, 'Ne EN 1905'),
              (8, 'Sans DATE'), (9, 'Note PRIVEE');
            INSERT INTO events (id, person_id, kind, date, place) VALUES
              (10, 1, 'naissance', '25 NOV 1731', NULL),
              (11, 1, 'décès', '15 OCT 1814', NULL),
              (13, 3, 'naissance', '1950', NULL),
              (20, 4, 'naissance', '1950', NULL), (21, 4, 'décès', '2010', NULL),
              (22, 5, 'naissance', '1950', NULL), (23, 5, 'décès', '2010', NULL),
              (24, 6, 'naissance', '1900', NULL),
              (25, 7, 'naissance', '1905', NULL),
              (26, 9, 'naissance', '1950', NULL), (27, 9, 'décès', '2010', NULL);
            INSERT INTO evidence (claim, event_id, certainty) VALUES
              ('décès prouvé', 21, 'A'),
              ('décès en notice', 23, 'B'),
              ('décès prouvé note privée', 27, 'A');
            UPDATE persons SET notes = '[prive]' WHERE id = 9;
            """
        )
        conn.commit()
        conn.close()

    def tearDown(self):
        self.tmp.close()

    def test_regle_complete(self):
        conn = self.tmp.connexion()
        try:
            self.assertTrue(oc.peut_etre_echangee(conn, 1))   # née en 1731
            self.assertFalse(oc.peut_etre_echangee(conn, 3))  # 1950 sans décès
            self.assertTrue(oc.peut_etre_echangee(conn, 4))   # 1950 + preuve A
            self.assertFalse(oc.peut_etre_echangee(conn, 5))  # preuve B seulement
            self.assertTrue(oc.peut_etre_echangee(conn, 6))   # 1900 exact
            self.assertFalse(oc.peut_etre_echangee(conn, 7))  # 1905 sans décès
            self.assertFalse(oc.peut_etre_echangee(conn, 8))  # sans aucune date
            # Note privée SANS décès : écartée même née avant 1900.
            conn.execute("INSERT INTO persons (id, full_name, notes) VALUES (10, 'Vieille PRIVE', '[prive]')")
            conn.execute("INSERT INTO events (id, person_id, kind, date) VALUES (30, 10, 'naissance', '1850')")
            conn.commit()
            self.assertFalse(oc.peut_etre_echangee(conn, 10))
        finally:
            conn.close()

    def test_personne_inconnue_ecartee(self):
        conn = self.tmp.connexion()
        try:
            self.assertFalse(oc.peut_etre_echangee(conn, 999))
        finally:
            conn.close()


class TestVerrou(unittest.TestCase):
    def test_un_seul_writer(self):
        tmp = BaseTemp()
        try:
            with oc.verrou_ecriture(tmp.base):
                with self.assertRaises(RuntimeError):
                    with oc.verrou_ecriture(tmp.base):
                        pass
            # Après libération, on peut reprendre.
            with oc.verrou_ecriture(tmp.base):
                pass
        finally:
            tmp.close()


class TestSauvegardeEtJournal(unittest.TestCase):
    def test_sauvegarde_horodatee(self):
        tmp = BaseTemp()
        try:
            conn = tmp.connexion()
            conn.execute("INSERT INTO persons (id, full_name) VALUES (1, 'Test')")
            conn.commit()
            conn.close()
            copie = oc.sauvegarder(tmp.base, "test", dossier=Path(tmp.dossier.name) / "tmp")
            self.assertTrue(copie.exists())
            self.assertIn("_avant-test.db", copie.name)
            lecture = oc.ouvrir_lecture(copie)
            self.assertEqual(
                lecture.execute("SELECT COUNT(*) FROM persons").fetchone()[0], 1)
            self.assertEqual(
                lecture.execute("PRAGMA integrity_check").fetchone()[0], "ok")
            lecture.close()
        finally:
            tmp.close()

    def test_journaliser(self):
        tmp = BaseTemp()
        try:
            conn = tmp.connexion()
            with conn:
                oc.journaliser(conn, "Filae", "requête test", "résultat test")
            row = conn.execute(
                "SELECT base, query, result FROM research_log").fetchone()
            self.assertEqual(row, ("Filae", "requête test", "résultat test"))
            conn.close()
        finally:
            tmp.close()

    def test_annoncer_journal(self):
        tmp = BaseTemp()
        try:
            chemin = Path(tmp.dossier.name) / "journal.md"
            oc.annoncer_journal("agent test", "recherche", "résultat", chemin=chemin)
            oc.annoncer_journal("agent test", "autre", "autre résultat", chemin=chemin)
            texte = chemin.read_text(encoding="utf-8")
            self.assertIn("| Heure | Agent | Recherche | Résultat |", texte)
            self.assertEqual(texte.count("| agent test |"), 2)
        finally:
            tmp.close()


class TestCadence(unittest.TestCase):
    def test_espace_les_transferts(self):
        cadence = oc.CadenceDocument(pace=0.05)
        debut = time.monotonic()
        cadence.attendre()
        cadence.attendre()
        cadence.attendre()
        self.assertGreaterEqual(time.monotonic() - debut, 0.09)

    def test_premier_appel_immediat(self):
        cadence = oc.CadenceDocument(pace=10)
        debut = time.monotonic()
        cadence.attendre()
        self.assertLess(time.monotonic() - debut, 1)


class TestUnicite(unittest.TestCase):
    def test_couches(self):
        tmp = BaseTemp()
        try:
            conn = tmp.connexion()
            with conn:
                oc.enregistrer_identite(conn, "filae.media.abc", 42)
                oc.enregistrer_identite(conn, "filae.page.p1", 42)
                oc.enregistrer_identite(conn, "filae.acte.a1", 42)
                conn.execute(
                    "INSERT INTO media (source_id, filename, sha256) VALUES (1, 'x.jpg', 'deadbeef')")
            self.assertTrue(oc.media_connu(conn, "abc"))
            self.assertFalse(oc.media_connu(conn, "zzz"))
            self.assertTrue(oc.page_connue(conn, "p1"))
            self.assertTrue(oc.acte_connu(conn, "a1"))
            self.assertTrue(oc.contenu_connu(conn, "deadbeef"))
            self.assertFalse(oc.contenu_connu(conn, "cafebabe"))
            conn.close()
        finally:
            tmp.close()


if __name__ == "__main__":
    unittest.main(verbosity=2)
