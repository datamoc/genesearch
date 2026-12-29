"""Tests de rotation_sauvegardes : fichiers synthétiques, aucune donnée réelle."""
import json
import tempfile
import unittest
from datetime import datetime, timedelta
from pathlib import Path

import rotation_sauvegardes as rot


def toucher(dossier: Path, nom: str, dt: datetime):
    chemin = dossier / nom
    chemin.write_bytes(b"synthetic")
    import os
    timestamp = dt.timestamp()
    os.utime(chemin, (timestamp, timestamp))
    return chemin


class RotationTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.dossier = Path(self.temp.name)
        self.maintenant = datetime(2026, 12, 25, 15, 30)  # un vendredi

    def analyser(self):
        return rot.analyser(self.dossier, self.maintenant)

    def test_meme_heure_meme_jour_on_garde_la_plus_recente(self):
        toucher(self.dossier, "arbre_20261225_100000.db", datetime(2026, 12, 25, 10, 0))
        toucher(self.dossier, "arbre_20261225_103000.db", datetime(2026, 12, 25, 10, 30))
        toucher(self.dossier, "arbre_20261225_110000.db", datetime(2026, 12, 25, 11, 0))
        conserves, supprimes, hors = self.analyser()
        self.assertEqual(len(conserves), 2)
        self.assertEqual(len(supprimes), 1)
        self.assertEqual(supprimes[0]["fichier"], "arbre_20261225_100000.db")
        self.assertEqual(hors, [])

    def test_semaine_courante_une_par_jour(self):
        # lundi et mardi de la semaine courante (aujourd'hui = vendredi)
        for jour, heure in ((21, 9), (21, 18), (22, 9), (22, 18)):
            dt = datetime(2026, 12, jour, heure)
            toucher(self.dossier, f"arbre_{dt.strftime('%Y%m%d_%H%M%S')}.db", dt)
        conserves, supprimes, _ = self.analyser()
        self.assertEqual(len(conserves), 2)  # un par jour
        self.assertEqual(len(supprimes), 2)
        self.assertTrue(all(c["periode"] == "jour" for c in conserves))

    def test_mois_courant_une_par_semaine(self):
        # semaines 49 et 50 de décembre 2026 (avant la semaine courante 52)
        for dt in (datetime(2026, 12, 3, 10), datetime(2026, 12, 4, 10),
                   datetime(2026, 12, 10, 10), datetime(2026, 12, 11, 10)):
            toucher(self.dossier, f"arbre_{dt.strftime('%Y%m%d_%H%M%S')}.db", dt)
        conserves, supprimes, _ = self.analyser()
        semaines = {c["cle"] for c in conserves if c["periode"] == "semaine"}
        self.assertEqual(len(semaines), 2)
        self.assertEqual(len(supprimes), 2)

    def test_annee_courante_une_par_mois(self):
        for dt in (datetime(2026, 3, 5, 10), datetime(2026, 3, 20, 10),
                   datetime(2026, 7, 5, 10), datetime(2026, 7, 20, 10)):
            toucher(self.dossier, f"arbre_{dt.strftime('%Y%m%d_%H%M%S')}.db", dt)
        conserves, supprimes, _ = self.analyser()
        mois = {c["cle"] for c in conserves if c["periode"] == "mois"}
        self.assertEqual(mois, {"2026-03", "2026-07"})
        self.assertEqual(len(supprimes), 2)

    def test_annees_precedentes_une_par_an(self):
        for dt in (datetime(2024, 2, 5, 10), datetime(2024, 11, 20, 10),
                   datetime(2025, 6, 5, 10), datetime(2025, 6, 20, 10)):
            toucher(self.dossier, f"arbre_{dt.strftime('%Y%m%d_%H%M%S')}.db", dt)
        conserves, supprimes, _ = self.analyser()
        ans = {c["cle"] for c in conserves if c["periode"] == "an"}
        self.assertEqual(ans, {"2024", "2025"})
        self.assertEqual(len(supprimes), 2)

    def test_sans_date_exploitable_hors_politique(self):
        # Copie de travail (nom hors arbre_*) : hors politique, conservée
        toucher(self.dossier, "copie_travail.db", datetime(2026, 12, 25, 10, 0))
        _, _, hors = self.analyser()
        self.assertEqual(len(hors), 1)
        self.assertEqual(hors[0]["fichier"], "copie_travail.db")
        # Sauvegarde arbre_* sans date dans le nom : repli sur le mtime
        toucher(self.dossier, "arbre_sans_date.db", datetime(2026, 12, 25, 10, 0))
        conserves, _, hors = self.analyser()
        self.assertEqual(len(conserves), 1)
        self.assertEqual(conserves[0]["source_date"], "mtime")
        self.assertEqual(len(hors), 1)
        # arbre.db jamais touché
        toucher(self.dossier, "arbre.db", datetime(2026, 12, 25, 10, 0))
        _, _, hors = self.analyser()
        self.assertEqual(len(hors), 2)
        self.assertIn("arbre.db", [h["fichier"] for h in hors])

    def test_format_date_tirets_sans_heure(self):
        toucher(self.dossier, "arbre_2026-12-24_avant-correction.db",
                datetime(2026, 12, 24, 12, 0))
        conserves, _, _ = self.analyser()
        self.assertEqual(conserves[0]["source_date"], "nom")
        self.assertEqual(conserves[0]["periode"], "jour")

    def test_nettoyer_dry_run_ne_supprime_rien(self):
        toucher(self.dossier, "arbre_20261225_100000.db", datetime(2026, 12, 25, 10, 0))
        toucher(self.dossier, "arbre_20261225_103000.db", datetime(2026, 12, 25, 10, 30))
        rapport = self.dossier / "rapport.json"
        code = rot.commande_nettoyer(self.dossier, False, rapport)
        self.assertEqual(code, 0)
        self.assertEqual(len(list(self.dossier.glob("*.db"))), 2)
        detail = json.loads(rapport.read_text(encoding="utf-8"))
        self.assertEqual(len(detail["a_supprimer"]), 1)
        self.assertFalse(detail["applique"])

    def test_nettoyer_appliquer_supprime(self):
        toucher(self.dossier, "arbre_20261225_100000.db", datetime(2026, 12, 25, 10, 0))
        toucher(self.dossier, "arbre_20261225_103000.db", datetime(2026, 12, 25, 10, 30))
        rapport = self.dossier / "rapport.json"
        code = rot.commande_nettoyer(self.dossier, True, rapport)
        self.assertEqual(code, 0)
        restants = sorted(p.name for p in self.dossier.glob("*.db"))
        self.assertEqual(restants, ["arbre_20261225_103000.db"])


if __name__ == "__main__":
    unittest.main()
