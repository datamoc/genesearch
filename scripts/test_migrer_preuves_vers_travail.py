#!/usr/bin/env python3
"""Tests de scripts/migrer_preuves_vers_travail.py.

Usage : python scripts/test_migrer_preuves_vers_travail.py
Base et fichiers jetables dans un dossier temporaire.
"""
import contextlib
import io
import json
import sqlite3
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import droits_agents
import migrer_preuves_vers_travail as m
import outils_communs as oc

SCHEMA = """
CREATE TABLE sources (id INTEGER PRIMARY KEY, label TEXT, reference TEXT,
                      url TEXT, local_file TEXT);
CREATE TABLE evidence (id INTEGER PRIMARY KEY, source_id INTEGER, certainty TEXT);
CREATE TABLE research_log (id INTEGER PRIMARY KEY, searched_on TEXT, base TEXT,
                           query TEXT, period TEXT, result TEXT, next_step TEXT);
"""
ARK = "https://exemple.fr/ark:/11971/vta1/daogrp/0/21"


class Migration(unittest.TestCase):
    def setUp(self):
        self.temporaire = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporaire.cleanup)
        self.dossier = Path(self.temporaire.name).resolve()
        self.base = self.dossier / "arbre.db"
        with contextlib.closing(sqlite3.connect(self.base)) as conn:
            conn.executescript(SCHEMA)

    def fichier(self, relatif, contenu=None):
        chemin = self.dossier / relatif
        chemin.parent.mkdir(parents=True, exist_ok=True)
        chemin.write_bytes((contenu or relatif).encode())
        return chemin

    def source(self, sid, local_file=None, reference="", url=None, label="Acte"):
        with contextlib.closing(sqlite3.connect(self.base)) as conn, conn:
            conn.execute("INSERT INTO sources VALUES (?,?,?,?,?)",
                         (sid, label, reference, url, local_file))

    def valeurs(self, base=None):
        with contextlib.closing(sqlite3.connect(base or self.base)) as conn:
            return dict(conn.execute("SELECT id, local_file FROM sources"))

    def lancer(self, *arguments):
        with contextlib.redirect_stdout(io.StringIO()):
            return m.main([str(a) for a in arguments])

    def essai(self, *options):
        copie = self.dossier / "copie.db"
        self.assertEqual(self.lancer("essai", self.base, copie, *options), 0)
        rapport = json.loads(Path(f"{copie}.rapport.json").read_text(encoding="utf-8"))
        return self.valeurs(copie), rapport

    def test_regle_1_cache_et_essai_sans_ecriture(self):
        self.fichier("tmp/cache_web/images/vta1/021.jpg")
        self.fichier("tmp/cache_web/images/vta1/FRAD_022.jpg")
        self.source(1, reference="images 21 et 22 sur 25", url=ARK)
        valeurs, rapport = self.essai()
        self.assertEqual(valeurs[1], "travail/sources/registres/vta1/021.jpg; "
                                     "travail/sources/registres/vta1/022.jpg")
        self.assertEqual(rapport["comptes"]["sources_par_regle"]["regle_1"], 1)
        self.assertFalse((self.dossier / "travail").exists())
        self.assertIsNone(self.valeurs()[1])

    def test_regle_2_tmp_garde_les_autres_chemins(self):
        self.fichier("travail/sources/a.jpg")
        self.fichier("tmp/x/b.png")
        self.fichier("tmp/notes.txt")
        self.source(1, "travail/sources/a.jpg; tmp/x/b.png; tmp/notes.txt; tmp/absent.jpg")
        valeurs, _ = self.essai()
        self.assertEqual(valeurs[1], "travail/sources/a.jpg; travail/sources/captures/b.png; "
                                     "travail/sources/captures/notes.txt; tmp/absent.jpg")

    def test_pas_d_ecrasement(self):
        self.fichier("travail/sources/captures/b.png", "ancien")
        self.fichier("tmp/b.png", "nouveau")
        self.source(1, "tmp/b.png")
        valeurs, _ = self.essai()
        self.assertRegex(valeurs[1], r"^travail/sources/captures/b_[0-9a-f]{8}\.png$")

    def test_regle_3_references(self):
        self.fichier("tmp/crops/acte_dupont.png")
        self.fichier("travail/sources/filae/34881928.jpg")
        self.fichier("tmp/a/double.jpg", "un")
        self.fichier("tmp/b/double.jpg", "deux")
        self.fichier("tmp/a/012.jpg")
        self.source(1, reference="vu sur « acte_dupont.png » et image 34881928.jpg.")
        self.source(2, reference="double.jpg, 012.jpg")
        self.source(3, reference="(tmp/a/012.jpg)")
        valeurs, rapport = self.essai()
        self.assertEqual(valeurs[1], "travail/sources/captures/acte_dupont.png; "
                                     "travail/sources/filae/34881928.jpg")
        self.assertIsNone(valeurs[2])
        self.assertEqual(valeurs[3], "travail/sources/captures/a_012.jpg")
        self.assertEqual([s["source_id"] for s in rapport["sans_image"]], [2])

    def test_regle_3_nom_nu_dans_le_dossier_voisin(self):
        self.fichier("tmp/cache_web/images/vta1/030.jpg")
        self.fichier("tmp/cache_web/images/vta1/031.jpg")
        self.fichier("tmp/cache_web/images/vta2/031.jpg")
        self.source(1, reference="tmp/cache_web/images/vta1/030.jpg et 031.jpg")
        valeurs, _ = self.essai()
        self.assertEqual(valeurs[1], "travail/sources/registres/vta1/030.jpg; "
                                     "travail/sources/registres/vta1/031.jpg")

    def test_regles_4_et_5(self):
        self.fichier("travail/sources/r/a.jpg")
        self.fichier("travail/sources/r/b.jpg")
        self.fichier("travail/c.jpg")
        self.source(1, "travail/sources/r/a.jpg; b.jpg")
        self.source(2, "travail/arbre.ged")
        liste = self.dossier / "images.json"
        liste.write_text(json.dumps([
            {"source_id": 2, "fichiers": ["travail/c.jpg", "travail/absent.jpg"]},
            {"source_id": 9, "fichiers": []}]))
        valeurs, rapport = self.essai("--images", liste)
        self.assertEqual(valeurs[1], "travail/sources/r/a.jpg; travail/sources/r/b.jpg")
        self.assertEqual(valeurs[2], "travail/arbre.ged; travail/c.jpg")
        self.assertEqual(len(rapport["anomalies"]), 2)

    def test_appliquer_exige_le_droit_puis_est_idempotent(self):
        self.fichier("tmp/b.png")
        self.source(1, "tmp/b.png")
        with mock.patch.dict("os.environ", {"ARBRE_AGENT": "test"}), \
                mock.patch.object(oc, "ROOT", self.dossier), \
                mock.patch.object(oc, "JOURNAL", self.dossier / "journal.md"):
            with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
                self.lancer("appliquer", self.base)
            self.assertFalse((self.dossier / "arbre.db.verrou").exists())
            droits_agents.accorder_droit(self.base, "test", ["scripts"])
            self.assertEqual(self.lancer("appliquer", self.base,
                                         "--rapport", self.dossier / "r1.json"), 0)
            self.assertEqual(self.lancer("appliquer", self.base,
                                         "--rapport", self.dossier / "r2.json"), 0)
        self.assertEqual(self.valeurs()[1], "travail/sources/captures/b.png")
        self.assertTrue((self.dossier / "travail/sources/captures/b.png").is_file())
        self.assertTrue((self.dossier / "tmp/b.png").is_file())
        second = json.loads((self.dossier / "r2.json").read_text(encoding="utf-8"))
        self.assertEqual(second["comptes"]["sources_modifiees"], 0)


if __name__ == "__main__":
    unittest.main()
