#!/usr/bin/env python3
"""Tests du module scripts/droits_agents.py (droits d'écriture par agent).

Usage : python scripts/test_droits_agents.py
Fichiers de droits jetables dans un dossier temporaire ; ne touche à aucune
vraie base ni au vrai fichier de droits.
"""
import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import droits_agents as da


class BaseTemp:
    """Dossier jetable avec une base factice (le fichier de droits vit à côté)."""

    def __init__(self):
        self.dossier = tempfile.TemporaryDirectory()
        self.base = Path(self.dossier.name) / "arbre.db"
        self.base.write_bytes(b"base factice")

    @property
    def chemin_droits(self):
        return da.chemin_droits(self.base)

    def close(self):
        self.dossier.cleanup()


class TestCheminDroits(unittest.TestCase):
    def test_nommage(self):
        self.assertEqual(
            da.chemin_droits(Path("x/arbre.db")),
            Path("x/arbre.droits-agents.json"),
        )


class TestAccorderEtVerifier(unittest.TestCase):
    def setUp(self):
        self.tmp = BaseTemp()

    def tearDown(self):
        self.tmp.close()

    def test_accorder_puis_droit_accorde(self):
        da.accorder_droit(self.tmp.base, "agent-test", ["scripts"])
        self.assertTrue(da.droit_accorde(self.tmp.base, "agent-test", "scripts"))

    def test_mauvaise_portee(self):
        da.accorder_droit(self.tmp.base, "agent-test", ["scripts"])
        self.assertFalse(
            da.droit_accorde(self.tmp.base, "agent-test", "mcp:journaliser_recherche")
        )

    def test_agent_inconnu(self):
        self.assertFalse(da.droit_accorde(self.tmp.base, "inconnu", "scripts"))

    def test_union_des_portees(self):
        da.accorder_droit(self.tmp.base, "agent-test", ["scripts"])
        da.accorder_droit(self.tmp.base, "agent-test", ["mcp:journaliser_recherche"])
        self.assertTrue(da.droit_accorde(self.tmp.base, "agent-test", "scripts"))
        self.assertTrue(
            da.droit_accorde(self.tmp.base, "agent-test", "mcp:journaliser_recherche")
        )
        agents = da.liste_agents(self.tmp.base)
        self.assertEqual(len(agents), 1)
        self.assertEqual(
            agents[0]["portees"], ["scripts", "mcp:journaliser_recherche"]
        )

    def test_revoquer(self):
        da.accorder_droit(self.tmp.base, "agent-test", ["scripts"])
        self.assertTrue(da.revoquer_droit(self.tmp.base, "agent-test"))
        self.assertFalse(da.droit_accorde(self.tmp.base, "agent-test", "scripts"))
        self.assertFalse(da.revoquer_droit(self.tmp.base, "agent-test"))

    def test_liste_agents_triee(self):
        da.accorder_droit(self.tmp.base, "zeta", ["scripts"])
        da.accorder_droit(self.tmp.base, "alpha", ["scripts"])
        agents = da.liste_agents(self.tmp.base)
        self.assertEqual([a["agent"] for a in agents], ["alpha", "zeta"])
        self.assertEqual(
            set(agents[0]), {"agent", "portees", "accorde_le", "derniere_utilisation"}
        )


class TestFichierCorrompu(unittest.TestCase):
    def setUp(self):
        self.tmp = BaseTemp()

    def tearDown(self):
        self.tmp.close()

    def test_json_corrompu_donne_structure_vide(self):
        self.tmp.chemin_droits.write_text("{ ce n'est pas du json", encoding="utf-8")
        self.assertEqual(da.charger_droits(self.tmp.base), {"version": 1, "agents": {}})
        self.assertFalse(da.droit_accorde(self.tmp.base, "agent-test", "scripts"))

    def test_fichier_absent_donne_structure_vide(self):
        self.assertEqual(da.charger_droits(self.tmp.base), {"version": 1, "agents": {}})

    def test_structure_inattendue_donne_structure_vide(self):
        self.tmp.chemin_droits.write_text('["pas", "un", "dict"]', encoding="utf-8")
        self.assertEqual(da.charger_droits(self.tmp.base), {"version": 1, "agents": {}})


class TestValidation(unittest.TestCase):
    def setUp(self):
        self.tmp = BaseTemp()

    def tearDown(self):
        self.tmp.close()

    def test_nom_agent_invalide(self):
        for invalide in ("", "   ", "x" * 101, "ag\x00ent", "ag\tent", 42):
            with self.subTest(invalide=invalide):
                with self.assertRaises(ValueError):
                    da.accorder_droit(self.tmp.base, invalide, ["scripts"])

    def test_portee_inconnue(self):
        with self.assertRaises(ValueError):
            da.accorder_droit(self.tmp.base, "agent-test", ["portee-inconnue"])
        with self.assertRaises(ValueError):
            da.accorder_droit(self.tmp.base, "agent-test", ["scripts", "bogus"])

    def test_nom_agent_nettoye(self):
        da.accorder_droit(self.tmp.base, "  agent-test  ", ["scripts"])
        self.assertTrue(da.droit_accorde(self.tmp.base, "agent-test", "scripts"))


class TestEcritureAtomique(unittest.TestCase):
    def setUp(self):
        self.tmp = BaseTemp()

    def tearDown(self):
        self.tmp.close()

    def test_json_valide_et_parseable(self):
        da.accorder_droit(self.tmp.base, "agent-test", ["scripts"])
        with self.tmp.chemin_droits.open(encoding="utf-8") as fichier:
            droits = json.load(fichier)
        self.assertEqual(droits["version"], 1)
        entree = droits["agents"]["agent-test"]
        self.assertEqual(entree["portees"], ["scripts"])
        self.assertRegex(entree["accorde_le"], r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$")

    def test_pas_de_fichier_temporaire_residuel(self):
        da.accorder_droit(self.tmp.base, "agent-test", ["scripts"])
        residus = [
            p.name
            for p in Path(self.tmp.dossier.name).iterdir()
            if p.name.endswith(".tmp")
        ]
        self.assertEqual(residus, [])


class TestExigerDroitEcriture(unittest.TestCase):
    def setUp(self):
        self.tmp = BaseTemp()

    def tearDown(self):
        self.tmp.close()

    def test_droit_accorde_retourne_le_nom(self):
        da.accorder_droit(self.tmp.base, "agent-test", ["scripts"])
        self.assertEqual(
            da.exiger_droit_ecriture(self.tmp.base, "agent-test"), "agent-test"
        )

    def test_sans_droit_systemexit_2_et_message(self):
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            with self.assertRaises(SystemExit) as contexte:
                da.exiger_droit_ecriture(self.tmp.base, "agent-test")
        self.assertEqual(contexte.exception.code, 2)
        message = stderr.getvalue()
        self.assertIn("Droit d'écriture non accordé à l'agent « agent-test »", message)
        self.assertIn("(portée « scripts »)", message)
        self.assertIn("onglet « Agents » d'arbre-gpui", message)

    def test_agent_par_defaut_resolu(self):
        da.accorder_droit(self.tmp.base, da.nom_agent_defaut(), ["scripts"])
        self.assertEqual(
            da.exiger_droit_ecriture(self.tmp.base), da.nom_agent_defaut()
        )


class TestMarquerUtilisation(unittest.TestCase):
    def setUp(self):
        self.tmp = BaseTemp()

    def tearDown(self):
        self.tmp.close()

    def test_met_a_jour_derniere_utilisation(self):
        da.accorder_droit(self.tmp.base, "agent-test", ["scripts"])
        self.assertIsNone(da.liste_agents(self.tmp.base)[0]["derniere_utilisation"])
        da.marquer_utilisation(self.tmp.base, "agent-test")
        utilisation = da.liste_agents(self.tmp.base)[0]["derniere_utilisation"]
        self.assertIsNotNone(utilisation)
        self.assertRegex(utilisation, r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$")

    def test_ne_leve_jamais_sur_fichier_absent(self):
        da.marquer_utilisation(self.tmp.base, "agent-test")  # ne doit pas lever
        self.assertEqual(da.charger_droits(self.tmp.base), {"version": 1, "agents": {}})

    def test_ne_leve_jamais_sur_dossier_inexistant(self):
        base = Path(self.tmp.dossier.name) / "inexistant" / "arbre.db"
        da.marquer_utilisation(base, "agent-test")  # ne doit pas lever

    def test_agent_sans_entree_ne_cree_rien(self):
        da.accorder_droit(self.tmp.base, "autre", ["scripts"])
        da.marquer_utilisation(self.tmp.base, "agent-test")
        self.assertEqual([a["agent"] for a in da.liste_agents(self.tmp.base)], ["autre"])


class TestNomAgentDefaut(unittest.TestCase):
    def test_variable_environnement(self):
        import os
        ancien = os.environ.get("ARBRE_AGENT")
        os.environ["ARBRE_AGENT"] = "agent-env"
        try:
            self.assertEqual(da.nom_agent_defaut(), "agent-env")
        finally:
            if ancien is None:
                del os.environ["ARBRE_AGENT"]
            else:
                os.environ["ARBRE_AGENT"] = ancien

    def test_defaut_stem_argv(self):
        import os
        ancien = os.environ.pop("ARBRE_AGENT", None)
        try:
            self.assertEqual(da.nom_agent_defaut(), Path(sys.argv[0]).stem)
        finally:
            if ancien is not None:
                os.environ["ARBRE_AGENT"] = ancien


if __name__ == "__main__":
    unittest.main(verbosity=2)
