#!/usr/bin/env python3
"""Tests de consulter.py : aucun accès réseau, aucune donnée familiale réelle."""
import json
import tempfile
import unittest
from contextlib import closing
from pathlib import Path

import consulter as co

DOSSIER = "/iiif/disk3/cache/AD12/FRAD012_EC/FRAD012_EC_000001/FRAD012_EC_000001_4E000001"
LIEN = f"https://archives.aveyron.fr{DOSSIER}/FRAD012_EC_000001_4E000001_003/FOND.TIF/0,0,9,9/9,9/0/default.jpg"
FICHE = "https://gw.geneanet.org/arbre?lang=fr&n=dupont&p=jean&type=fiche"


class ConsulterTest(unittest.TestCase):
    def setUp(self):
        self.dossier = tempfile.TemporaryDirectory()
        self.addCleanup(self.dossier.cleanup)
        self.cache = Path(self.dossier.name)
        self.base = co.ouvrir(self.cache)
        self.addCleanup(self.base.close)

    def test_adresses_equivalentes(self):
        self.assertEqual(co.cle_url(FICHE), co.cle_url("https://gw.geneanet.org/arbre?p=jean&n=dupont&oc=0"))
        self.assertNotEqual(co.cle_url(FICHE), co.cle_url(FICHE + "&oc=1"))
        self.assertNotEqual(co.cle_url(FICHE), co.cle_url(FICHE.replace("type=fiche", "type=tree")))

    def test_import_du_journal(self):
        textes = [f"[get_page_text] Title: Jean DUPONT\nURL: {FICHE}\nSource element: <div>\n---\n" + "Né en 1750. " * 10,
                  "[navigate] Navigated to https://archives.aveyron.fr/ark:/11971/vta52abc/daogrp/0/3",
                  "[javascript_tool:javascript_exec] " + LIEN,
                  "[navigate] Navigated to https://archives.aveyron.fr/archive/resultats",
                  LIEN.replace("4E000001", "4E000002")]
        entree = {"timestamp": "2026-12-24T05:00:00Z", "message": {"content": [
            {"type": "tool_result", "content": [{"type": "text", "text": t} for t in textes]}]}}
        journal = self.cache / "j.jsonl"
        journal.write_text("illisible\n" + json.dumps(entree), encoding="utf-8")
        self.assertEqual(co.importer(self.base, journal), (1, 1))
        self.assertEqual(co.importer(self.base, journal), (0, 0))
        self.assertEqual(self.base.execute("SELECT ark, dossier FROM registres").fetchall(), [("vta52abc", DOSSIER)])
        lignes, total = co.chercher(self.base, self.cache / "absent.db", ["DUPÔNT", "1750"])
        self.assertEqual(total, 1)

    def test_image_chargee_une_seule_fois(self):
        co.ajouter_registre(self.base, "ark:/11971/vta52abc", LIEN)
        demandes = []

        def charger(url):
            demandes.append(url)
            return b"\xff\xd8image"

        for _ in range(2):
            chemin = co.image(self.base, self.cache, "vta52abc", 12, "5,50,92,25", charger, lambda *a: None)
        self.assertTrue(chemin.exists())
        self.assertEqual(len(demandes), 1)
        self.assertTrue(demandes[0].endswith("_4E000001_012/FOND.TIF/pct:5,50,92,25/1400,/0/default.jpg"))

    def test_numeros_a_quatre_chiffres(self):
        co.ajouter_registre(self.base, "vta52abc", LIEN.replace("_003/FOND", "_0003/FOND"))
        vues = []
        co.image(self.base, self.cache, "vta52abc", 12,
                 charger=lambda url: vues.append(url) or b"\xff\xd8", attendre=lambda *a: None)
        self.assertIn("_0012/FOND.TIF", vues[0])

    def test_refus(self):
        with self.assertRaises(co.Refus):
            co.telecharger("https://gw.geneanet.org/arbre")
        with self.assertRaises(co.Refus):
            co.telecharger("https://archives.aveyron.fr/ark:/11971/vta52abc")
        with self.assertRaises(co.Refus):
            co.image(self.base, self.cache, "vtainconnu", 1)
        with self.assertRaises(co.Refus):
            co.lire_zone("50,0,60,20")
        with self.assertRaises(co.Refus):
            co.deposer(self.base, FICHE, "  ")

    def test_dossier_projet(self):
        (self.cache / "arbre.db").touch()
        sous = self.cache / "a" / "b"
        sous.mkdir(parents=True)
        self.assertEqual(co.dossier_projet(sous), self.cache)

    def test_dossier_projet_marqueurs_migration(self):
        for nom in ("tmp", "travail", "sources", "cache_web"):
            with self.subTest(nom=nom):
                with tempfile.TemporaryDirectory() as dossier:
                    racine = Path(dossier)
                    (racine / nom).mkdir()
                    sous = racine / "a" / "b"
                    sous.mkdir(parents=True)
                    self.assertEqual(co.dossier_projet(sous), racine)

    def test_reperes_film_map(self):
        self.assertEqual(co.ajouter_repere(self.base, "ark:/11971/vta52abc", 20, "septembre 1790", "agent1"), "vta52abc")
        co.ajouter_repere(self.base, "vta52abc", 18, "juin 1790")
        co.ajouter_repere(self.base, "vta52abc", 20, "septembre 1790 (corrigé)", "agent2")
        lignes = co.lister_reperes(self.base, "vta52abc")
        self.assertEqual(lignes, [
            ("vta52abc", 18, "juin 1790", None),
            ("vta52abc", 20, "septembre 1790 (corrigé)", "agent2"),
        ])
        with self.assertRaises(co.Refus):
            co.ajouter_repere(self.base, "vta52abc", 0, "invalide")
        with self.assertRaises(co.Refus):
            co.ajouter_repere(self.base, "vta52abc", 5, "   ")

    def test_pause_commune(self):
        pauses = []
        with closing(co.ouvrir(self.cache)) as autre:
            for base in (self.base, autre, self.base):
                co.attendre_tour(base, "h", 5, lambda: 100.0, pauses.append)
        self.assertEqual(pauses, [5.0, 10.0])


if __name__ == "__main__":
    unittest.main()
