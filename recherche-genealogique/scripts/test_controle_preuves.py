#!/usr/bin/env python3
"""Synthetic tests for controle_preuves; no real family data."""
import contextlib
import hashlib
import io
import json
import sqlite3
import tempfile
import unittest
from pathlib import Path

import controle_preuves as cp


SCHEMA = """
CREATE TABLE persons (id INTEGER PRIMARY KEY, full_name TEXT);
CREATE TABLE sources (id INTEGER PRIMARY KEY, label TEXT, local_file TEXT, url TEXT, reference TEXT);
CREATE TABLE events (id INTEGER PRIMARY KEY, person_id INTEGER, kind TEXT, date TEXT, place TEXT);
CREATE TABLE relations (id INTEGER PRIMARY KEY, person_a INTEGER, person_b INTEGER, kind TEXT);
CREATE TABLE evidence (id INTEGER PRIMARY KEY, claim TEXT, certainty TEXT, notes TEXT,
                       source_id INTEGER, event_id INTEGER, relation_id INTEGER, reader TEXT);
"""


def seed(conn, structured_names=False):
    if structured_names:
        conn.executescript(SCHEMA.replace(
            "CREATE TABLE persons (id INTEGER PRIMARY KEY, full_name TEXT);",
            "CREATE TABLE persons (id INTEGER PRIMARY KEY, full_name TEXT, "
            "given_names TEXT, surname TEXT);"))
        conn.execute("INSERT INTO persons VALUES (1,'Parent SYNTHETIQUE','Parent','SYNTHETIQUE')")
        conn.execute("INSERT INTO persons VALUES (2,'Enfant SYNTHETIQUE','Enfant','SYNTHETIQUE')")
    else:
        conn.executescript(SCHEMA)
        conn.execute("INSERT INTO persons VALUES (1,'Parent SYNTHETIQUE')")
        conn.execute("INSERT INTO persons VALUES (2,'Enfant SYNTHETIQUE')")
    conn.execute("INSERT INTO sources VALUES (1,'Source test',NULL,'https://example.test','cote')")
    conn.execute("INSERT INTO events VALUES (1,1,'naissance','1800','Lieu test')")
    conn.execute("INSERT INTO relations VALUES (1,1,2,'parent')")
    conn.execute("INSERT INTO evidence VALUES (100,'Naissance','B','notice',1,1,NULL,'import')")
    conn.execute("INSERT INTO evidence VALUES (101,'Filiation','B','notice',1,NULL,1,'import')")


def connection(structured_names=False):
    conn = sqlite3.connect(":memory:")
    seed(conn, structured_names=structured_names)
    return conn


def add_proof(conn, identifier, certainty="A", notes="« transcription »", source_id=1,
              event_id=1, relation_id=None, reader="Lectrice", claim="Fait test"):
    conn.execute(
        "INSERT INTO evidence(id,claim,certainty,notes,source_id,event_id,relation_id,reader) "
        "VALUES (?,?,?,?,?,?,?,?)",
        (identifier, claim, certainty, notes, source_id, event_id, relation_id, reader))


class ControlePreuvesTests(unittest.TestCase):
    def test_leading_deduction_and_empty_A_are_detected(self):
        conn = connection()
        add_proof(conn, 1, notes="Déduit de fils légitime")
        add_proof(conn, 2, notes="")
        add_proof(conn, 3)
        add_proof(conn, 4, certainty="C", notes="Déduit de fils légitime", event_id=None, relation_id=1)
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["counts"].get("deduction_en_A"), 1)
        self.assertEqual(report["counts"].get("A_sans_transcription"), 1)
        self.assertEqual(report["total"], 2)

    def test_tree_mention_later_is_not_a_leading_deduction(self):
        conn = connection()
        add_proof(conn, 1, notes="« acte » ; les arbres indiquaient une autre date")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["total"], 0)

    def test_nonempty_comment_without_quotation_is_not_a_transcription(self):
        conn = connection()
        add_proof(conn, 1, notes="Acte consulté, sans citation")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["counts"].get("A_sans_transcription"), 1)
        self.assertEqual(report["total"], 1)
        issue = report["issues"][0]
        self.assertEqual(issue["notes"], "Acte consulté, sans citation")
        self.assertEqual(issue["event_id"], 1)
        self.assertEqual(issue["reader"], "Lectrice")
        self.assertEqual(issue["source_label"], "Source test")
        self.assertEqual(issue["event_kind"], "naissance")

    def test_missing_and_existing_files(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "present.png").write_bytes(b"synthetic")
            conn = connection()
            conn.execute("UPDATE sources SET local_file='present.png' WHERE id=1")
            conn.execute("INSERT INTO sources VALUES (2,'Absente','missing.png','https://example.test/absent',NULL)")
            add_proof(conn, 1, source_id=1)
            add_proof(conn, 2, source_id=2)
            report = cp.audit_connection(conn, root)
            self.assertEqual(report["total"], 1)
            self.assertEqual(report["issues"][0]["type"], "fichier_manquant")
            self.assertEqual(report["issues"][0]["source_id"], 2)
            self.assertTrue(report["issues"][0]["prive"])

    def test_snapshot_discovers_project_root_for_relative_files(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            backup = root / "sauvegardes"
            backup.mkdir()
            (backup / "sources").mkdir()  # marqueur proche non confirmé : à ignorer
            (root / "arbre.db").write_bytes(b"")
            (root / "sources").mkdir()
            (root / "sources" / "present.png").write_bytes(b"synthetic")
            db_path = backup / "copy.db"
            conn = sqlite3.connect(db_path)
            seed(conn)
            conn.execute("UPDATE sources SET local_file='sources/present.png' WHERE id=1")
            add_proof(conn, 1)
            conn.commit()
            conn.close()
            self.assertEqual(cp.default_project_root(db_path), root.resolve())
            explicit = cp.audit_database(db_path, backup)
            self.assertEqual(explicit["counts"].get("fichier_manquant"), 1)
            discovered = cp.audit_database(db_path)
            self.assertEqual(discovered["counts"].get("fichier_manquant", 0), 0)

    def test_cli_root_overrides_discovered_root(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            project = root / "project"
            backup = project / "sauvegardes"
            backup.mkdir(parents=True)
            (project / "arbre.db").write_bytes(b"")
            (project / "sources").mkdir()
            other = root / "other"
            other.mkdir()
            (other / "present.png").write_bytes(b"synthetic")
            db_path = backup / "copy.db"
            conn = sqlite3.connect(db_path)
            seed(conn)
            conn.execute("UPDATE sources SET local_file='present.png' WHERE id=1")
            add_proof(conn, 1)
            conn.commit()
            conn.close()
            for option in ("--root", "--racine"):
                with self.subTest(option=option):
                    json_path = root / (option[2:] + ".json")
                    with contextlib.redirect_stdout(io.StringIO()):
                        status = cp.main([str(db_path), option, str(other),
                                          "--json", str(json_path)])
                    report = json.loads(json_path.read_text(encoding="utf-8"))
                    self.assertEqual(status, 0)
                    self.assertEqual(report["counts"].get("fichier_manquant", 0), 0)

    def test_default_root_requires_confirmation_and_supports_cache_web(self):
        for marker in ("sources", "cache_web", "tmp", "travail"):
            with self.subTest(marker=marker), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                backup = root / "sauvegardes"
                backup.mkdir()
                (root / marker).mkdir()
                (backup / marker).mkdir()  # plus proche, mais sans arbre.db : non confirmé
                db_path = backup / "copy.db"
                db_path.write_bytes(b"")
                self.assertEqual(cp.default_project_root(db_path), backup)
                (root / "arbre.db").write_bytes(b"")
                self.assertEqual(cp.default_project_root(db_path), root.resolve())

    def test_default_root_search_is_bounded(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "arbre.db").write_bytes(b"")
            (root / "sources").mkdir()
            deep = root / "a" / "b" / "c" / "d" / "sauvegardes"
            deep.mkdir(parents=True)
            db_path = deep / "copy.db"
            db_path.write_bytes(b"")
            self.assertEqual(cp.default_project_root(db_path), deep)

    def test_explicit_missing_root_is_an_error(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            db_path = root / "copy.db"
            db_path.write_bytes(b"")
            missing = root / "absent"
            with self.assertRaises(OSError):
                cp.audit_database(db_path, missing)
            errors = io.StringIO()
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(errors):
                status = cp.main([str(db_path), "--racine", str(missing)])
            self.assertEqual(status, 1)
            self.assertIn("Racine de projet invalide", errors.getvalue())

    def test_source_target_and_reader_integrity(self):
        conn = connection()
        conn.execute("INSERT INTO sources VALUES (2,'Sans renvoi',NULL,NULL,NULL)")
        add_proof(conn, 1, source_id=2, reader="")
        add_proof(conn, 2, event_id=999)
        add_proof(conn, 3, event_id=None)
        add_proof(conn, 4, certainty="B", source_id=999)
        add_proof(conn, 5, event_id=None, relation_id=999)
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["counts"].get("A_source_sans_reference"), 1)
        self.assertEqual(report["counts"].get("A_sans_lecteur"), 1)
        self.assertEqual(report["counts"].get("A_sans_cible"), 1)
        self.assertEqual(report["counts"].get("preuve_sans_source"), 1)
        sourceless = next(issue for issue in report["issues"] if issue["type"] == "preuve_sans_source")
        self.assertEqual(sourceless["certainty"], "B")
        self.assertEqual(sourceless["event_id"], 1)
        self.assertEqual(sourceless["reader"], "Lectrice")
        self.assertEqual(report["counts"].get("cible_orpheline"), 2)
        self.assertEqual(report["total"], 6)

    def test_unsupported_facts_are_private_and_counted(self):
        conn = connection()
        conn.execute("INSERT INTO events VALUES (2,2,'décès','1900','Lieu privé synthétique')")
        conn.execute("INSERT INTO relations VALUES (2,1,2,'époux')")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["counts"].get("evenement_sans_preuve"), 1)
        self.assertEqual(report["counts"].get("relation_sans_preuve"), 1)
        self.assertEqual(report["total"], 2)
        self.assertTrue(all(issue.get("prive") for issue in report["issues"]))

    def test_c_only_relation_has_separate_private_review_file(self):
        conn = connection()
        conn.execute("INSERT INTO relations VALUES (2,1,2,'époux')")
        conn.execute("INSERT INTO relations VALUES (3,2,1,'parent')")
        add_proof(conn, 2, certainty="C", event_id=None, relation_id=2,
                  notes="[DÉDUCTION] union supposée", claim="Union C synthétique")
        add_proof(conn, 3, certainty="C", event_id=None, relation_id=2,
                  notes="[DÉDUCTION] second indice", claim="Second C synthétique")
        add_proof(conn, 4, certainty="C", event_id=None, relation_id=3,
                  notes="[DÉDUCTION] filiation supposée")
        add_proof(conn, 5, certainty="B", event_id=None, relation_id=3,
                  notes="notice", claim="Filiation B synthétique")
        conn.execute("INSERT INTO relations VALUES (4,1,2,'époux')")
        conn.execute("INSERT INTO relations VALUES (5,2,1,'parent')")
        add_proof(conn, 6, certainty="A", event_id=None, relation_id=4,
                  notes="« acte direct »", claim="Union A synthétique")
        add_proof(conn, 7, certainty="C", event_id=None, relation_id=4,
                  notes="[DÉDUCTION] complément")
        add_proof(conn, 8, certainty="C", event_id=None, relation_id=5,
                  notes="[DÉDUCTION] filiation")
        add_proof(conn, 9, certainty=None, event_id=None, relation_id=5,
                  notes="certitude inconnue")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["counts"].get("relation_C_a_verifier"), 1)
        self.assertEqual(report["counts"].get("relation_sans_preuve", 0), 0)
        self.assertEqual([row["id"] for row in report["relations_C_a_verifier"]], [2])
        issue = report["relations_C_a_verifier"][0]
        self.assertTrue(issue["prive"])
        self.assertEqual(issue["kind"], "époux")
        self.assertEqual([proof["evidence_id"] for proof in issue["preuves_C"]], [2, 3])
        self.assertEqual(issue["preuves_C"][0]["claim"], "Union C synthétique")
        self.assertNotIn(1, [row["id"] for row in report["relations_C_a_verifier"]])
        self.assertNotIn(3, [row["id"] for row in report["relations_C_a_verifier"]])
        self.assertNotIn(4, [row["id"] for row in report["relations_C_a_verifier"]])
        self.assertNotIn(5, [row["id"] for row in report["relations_C_a_verifier"]])

    def test_relation_priority_uses_relevant_events_and_keeps_A_transcription(self):
        conn = connection()
        conn.execute("INSERT INTO events VALUES (2,2,'naissance','1820','Lieu enfant')")
        conn.execute("INSERT INTO events VALUES (3,1,'mariage','1810','Lieu union')")
        add_proof(conn, 2, event_id=2, notes="« parents nommés »")
        add_proof(conn, 3, event_id=3, notes="« époux nommés »",
                  claim="Parent SYNTHETIQUE : mariage avec Enfant SYNTHETIQUE")
        conn.execute("INSERT INTO relations VALUES (2,1,2,'parent')")
        conn.execute("INSERT INTO relations VALUES (3,1,2,'époux')")
        conn.execute("INSERT INTO relations VALUES (4,2,1,'parent')")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["priorites_relations"], {"A_a_relire": 2, "B_a_recouper": 1})
        self.assertEqual([issue["id"] for issue in report["relations_priorite_A"]], [2, 3])
        filiation = next(issue for issue in report["issues"] if issue.get("id") == 2)
        self.assertEqual(filiation["indices_A"][0]["evidence_id"], 2)
        self.assertEqual(filiation["indices_A"][0]["notes"], "« parents nommés »")
        inverse = next(issue for issue in report["issues"] if issue.get("id") == 4)
        self.assertEqual(inverse["priority"], "B_a_recouper")
        self.assertEqual(inverse["indices_A"], [])

    def test_unrelated_A_death_does_not_prioritize_a_spouse_relation(self):
        conn = connection()
        conn.execute("INSERT INTO events VALUES (2,2,'décès','1900','Lieu test')")
        add_proof(conn, 2, event_id=2)
        conn.execute("INSERT INTO relations VALUES (2,1,2,'époux')")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["priorites_relations"], {"sans_indice": 1})
        relation = report["relations_priorite_A"]
        self.assertEqual(relation, [])
        issue = next(issue for issue in report["issues"] if issue["type"] == "relation_sans_preuve")
        self.assertEqual(issue["priority"], "sans_indice")
        self.assertEqual(issue["indices_A"], [])
        self.assertEqual([event["kind"] for event in issue["person_a_events"]], ["naissance"])
        self.assertEqual([event["kind"] for event in issue["person_b_events"]], ["décès"])
        self.assertEqual(issue["person_a_events"][0]["place"], "Lieu test")
        self.assertEqual([relation["id"] for relation in report["relations_sans_indice"]], [2])

    def test_union_A_requires_other_spouse_but_B_lead_is_preserved(self):
        conn = connection()
        conn.execute("INSERT INTO relations VALUES (2,1,2,'époux')")
        conn.execute("INSERT INTO events VALUES (2,1,'mariage','01 JAN 1810','Lieu union')")
        conn.execute("INSERT INTO events VALUES (3,2,'mariage','02 JAN 1810','Autre lieu')")
        add_proof(conn, 2, event_id=2, claim="Parent SYNTHETIQUE : mariage 01 JAN 1810",
                  notes="« acte sans nom de l'autre conjoint »")
        add_proof(conn, 3, certainty="B", event_id=3, notes="notice",
                  claim="Enfant SYNTHETIQUE : mariage 02 JAN 1810")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["priorites_relations"], {"B_a_recouper": 1})
        self.assertEqual(report["relations_priorite_A"], [])
        issue = next(issue for issue in report["issues"]
                     if issue["type"] == "relation_sans_preuve")
        self.assertEqual(issue["id"], 2)
        self.assertEqual(issue["indice_niveaux"], {"B": 1})
        self.assertEqual(issue["indices_A"], [])
        self.assertEqual(issue["indices_ecartes_conjoint_non_etabli"], [2])

    def test_spouse_name_match_uses_structured_names_and_explicit_person_id(self):
        exemple = {"full_name": "Marie Catherine EXEMPLE",
                   "given_names": "Marie Catherine", "surname": "EXEMPLE"}
        proof = {"evidence_claim": "Baptiste FICTIF : mariage",
                 "notes": "« la dame Exemple Catherine »", "source_label": None,
                 "reference": None}
        self.assertTrue(cp.proof_mentions_person(101, exemple, proof, include_source=False))
        inconnu = {"full_name": "Marie INCONNU", "given_names": "Marie", "surname": "INCONNU"}
        self.assertFalse(cp.proof_mentions_person(102, inconnu, proof, include_source=True))
        explicit_id = {"evidence_claim": "Personne n°103 avec personne n°102", "notes": None,
                       "source_label": None, "reference": None}
        self.assertTrue(cp.proof_mentions_person(102, inconnu, explicit_id, include_source=False))
        act_number = {"evidence_claim": "Mariage n°102", "notes": None,
                      "source_label": None, "reference": None}
        self.assertFalse(cp.proof_mentions_person(102, inconnu, act_number, include_source=False))

    def test_spouse_name_match_requires_given_name_and_ignores_marital_words(self):
        derived = {"full_name": "Marie INCONNU", "given_names": None, "surname": "INCONNU"}
        named = {"evidence_claim": "Marie INCONNU : mariage", "notes": None,
                 "source_label": None, "reference": None}
        self.assertTrue(cp.proof_mentions_person(102, derived, named, include_source=False))
        surname_only = {"full_name": "INCONNU", "given_names": None, "surname": "INCONNU"}
        self.assertFalse(cp.proof_mentions_person(102, surname_only, named, include_source=False))
        fictive = {"full_name": "Marie DE LA FICTIVE", "given_names": "Marie",
                   "surname": "DE LA FICTIVE"}
        marital = {"evidence_claim": "Mariage", "notes": "« marié au village de la Fictive »",
                   "source_label": None, "reference": None}
        self.assertFalse(cp.proof_mentions_person(109, fictive, marital, include_source=False))
        actual_name = {"evidence_claim": "Mariage", "notes": "« Marie de la Fictive »",
                       "source_label": None, "reference": None}
        self.assertTrue(cp.proof_mentions_person(109, fictive, actual_name, include_source=False))

    def test_spouse_name_match_strips_urls_in_claim_and_notes(self):
        fictif = {"full_name": "Baptiste FICTIF", "given_names": "Baptiste", "surname": "FICTIF"}
        url_only = {"evidence_claim": "Marie INCONNU : mariage",
                    "notes": "https://example.test/n=fictif&p=baptiste) www.example.test/fictif/baptiste",
                    "source_label": "Arbre (https://example.test?n=fictif&p=baptiste)",
                    "reference": None}
        self.assertFalse(cp.proof_mentions_person(103, fictif, url_only, include_source=False))
        self.assertFalse(cp.proof_mentions_person(103, fictif, url_only, include_source=True))
        url_only["notes"] = "Baptiste FICTIF"
        url_only["source_label"] = None
        self.assertTrue(cp.proof_mentions_person(103, fictif, url_only, include_source=False))

    def test_structured_columns_and_lowercase_certainty_in_audit_path(self):
        conn = connection(structured_names=True)
        conn.execute("INSERT INTO relations VALUES (2,1,2,'époux')")
        conn.execute("INSERT INTO events VALUES (2,1,'mariage','01 JAN 1810','Lieu union')")
        add_proof(conn, 2, certainty="a", event_id=2,
                  claim="Parent SYNTHETIQUE : mariage avec Enfant SYNTHETIQUE")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["priorites_relations"], {"A_a_relire": 1})
        issue = next(issue for issue in report["issues"]
                     if issue["type"] == "relation_sans_preuve")
        self.assertEqual(issue["indice_niveaux"], {"A": 1})
        self.assertEqual([proof["evidence_id"] for proof in issue["indices_A"]], [2])

    def test_excluded_only_A_union_becomes_sans_indice_with_events(self):
        conn = connection(structured_names=True)
        conn.execute("INSERT INTO relations VALUES (2,1,2,'époux')")
        conn.execute("INSERT INTO events VALUES (2,1,'mariage','01 JAN 1810','Lieu union')")
        add_proof(conn, 2, event_id=2, claim="Parent SYNTHETIQUE : mariage n°2",
                  notes="« acte sans nom de l'autre conjoint »")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["priorites_relations"], {"sans_indice": 1})
        self.assertEqual([row["id"] for row in report["relations_sans_indice"]], [2])
        issue = report["relations_sans_indice"][0]
        self.assertEqual(issue["indices_ecartes_conjoint_non_etabli"], [2])
        self.assertIn("person_a_events", issue)
        self.assertIn("person_b_events", issue)

    def test_exact_date_formats_and_approximations(self):
        cases = {
            "02 APR 1833": (1833, 4, 2),
            "1833-04-02": (1833, 4, 2),
            "2 avril 1833": (1833, 4, 2),
            "1er avril 1833": (1833, 4, 1),
            "2/4/1833": (1833, 4, 2),
            "2. April 1833": (1833, 4, 2),
        }
        for text, expected in cases.items():
            with self.subTest(text=text):
                self.assertEqual(cp.exact_event_date(text), expected)
        for text in ("ABT 02 APR 1833", "vers 2 avril 1833", "1833",
                     "BET 1 APR 1833 AND 2 APR 1833", "32 APR 1833",
                     "09-10 DEC 1757", "1-2 avril 1833"):
            with self.subTest(ignored=text):
                self.assertIsNone(cp.exact_event_date(text))

    def test_date_divergence_requires_one_exact_date_of_the_same_kind(self):
        self.assertEqual(
            cp.date_divergence("02 APR 1833", "naissance", "Michel : naissance 01 APR 1833"),
            ("1833-04-02", "1833-04-01"))
        self.assertIsNone(cp.date_divergence(
            "02 APR 1833", "naissance", "Michel : naissance 2 avril 1833"))
        self.assertIsNone(cp.date_divergence(
            "02 APR 1833", "naissance", "Michel : décès 01 APR 1833"))
        self.assertIsNone(cp.date_divergence(
            "02 APR 1833", "naissance", "naissance 01 APR 1833 ou 02 APR 1833"))
        self.assertIsNone(cp.date_divergence(
            "09 DEC 1757", "naissance", "Isabelle : naissance 09-10 DEC 1757"))
        self.assertIsNone(cp.date_divergence(
            "ABT 02 APR 1833", "naissance", "naissance 01 APR 1833"))
        self.assertIsNone(cp.date_divergence(
            "02 APR 1833", "naissance", "naissance vers 01 APR 1833"))
        self.assertIsNone(cp.date_divergence(
            "1833", "naissance", "naissance 01 APR 1833"))

    def test_exact_claim_date_rejects_suffix_approximation_and_all_multi_dates(self):
        self.assertIsNone(cp.exact_claim_date(
            "Parent : naissance 01 APR 1833 ?", "naissance"))
        self.assertIsNone(cp.exact_claim_date(
            "Parent : naissance vers le tout début du mois 01 APR 1833", "naissance"))
        self.assertIsNone(cp.exact_claim_date(
            "Parent : décès vers 10 FEB 1698 et inhumation 11 FEB 1698", "décès"))
        self.assertIsNone(cp.exact_claim_date(
            "Parent : décès vers 10 FEB 1698 ; inhumation vers 11 FEBRUARY 1698 ; mention 12 FEB 1698",
            "décès"))
        self.assertEqual(cp.exact_claim_date(
            "Parent : naissance 1 janvier 1833", "naissance"), (1833, 1, 1))
        self.assertEqual(cp.exact_claim_date(
            "Parent : naissance 1 février 1833", "naissance"), (1833, 2, 1))

    def test_audit_flags_private_exact_date_divergence(self):
        conn = connection()
        conn.execute("UPDATE events SET date='02 APR 1833' WHERE id=1")
        add_proof(conn, 1, event_id=1, claim="Parent SYNTHETIQUE : naissance 01 APR 1833",
                  notes="« 1 avril 1833 ; l'arbre indiquait 2 avril »")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["counts"].get("date_A_divergente"), 1)
        self.assertEqual(report["total"], 1)
        issue = report["dates_A_divergentes"][0]
        self.assertTrue(issue["prive"])
        self.assertEqual(issue["event_id"], 1)
        self.assertEqual(issue["event_date_normalisee"], "1833-04-02")
        self.assertEqual(issue["preuve_date_normalisee"], "1833-04-01")

    def test_divergent_a_proof_dates_is_conservative(self):
        proofs = [
            {"proof_id": 1, "claim": "Parent : naissance 26 MAY 1755", "source_id": 10},
            {"proof_id": 2, "claim": "Parent : naissance 27 mai 1755", "source_id": 11},
        ]
        divergent = cp.divergent_a_proof_dates(proofs, "naissance")
        self.assertEqual([proof["id"] for proof in divergent], [1, 2])
        self.assertEqual([proof["date_normalisee"] for proof in divergent],
                         ["1755-05-26", "1755-05-27"])
        same_date = [proofs[0], {"proof_id": 2, "claim": "Parent : naissance 1755-05-26"}]
        self.assertEqual(cp.divergent_a_proof_dates(same_date, "naissance"), [])
        mixed_levels = [{"proof_id": 1, "certainty": "B", "claim": "Parent : naissance 26 MAY 1755"},
                        {"proof_id": 2, "certainty": "A", "claim": "Parent : naissance 27 MAY 1755"}]
        self.assertEqual(cp.divergent_a_proof_dates(mixed_levels, "naissance"), [])
        approximate = [proofs[0], {"proof_id": 2, "claim": "Parent : naissance vers 27 MAY 1755"}]
        self.assertEqual(cp.divergent_a_proof_dates(approximate, "naissance"), [])
        multiple = [{"proof_id": 1, "claim": "Parent : décès 10 FEB 1698 et inhumation 11 FEB 1698"},
                    {"proof_id": 2, "claim": "Parent : décès 10 FEB 1698"}]
        self.assertEqual(cp.divergent_a_proof_dates(multiple, "décès"), [])
        self.assertEqual(cp.divergent_a_proof_dates(proofs, "décès"), [])

    def test_audit_flags_private_A_A_divergence_with_exact_event_date(self):
        conn = connection()
        conn.execute("UPDATE events SET date='27 MAY 1755' WHERE id=1")
        add_proof(conn, 1, event_id=1, claim="Parent SYNTHETIQUE : naissance 26 MAY 1755")
        add_proof(conn, 2, event_id=1, claim="Parent SYNTHETIQUE : naissance 27 MAY 1755")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["counts"].get("date_A_A_divergente"), 1)
        self.assertEqual(report["counts"].get("date_A_divergente"), 1)
        self.assertEqual(report["total"], 2)
        issue = report["dates_A_A_divergentes"][0]
        self.assertTrue(issue["prive"])
        self.assertEqual(issue["id"], 1)
        self.assertEqual(issue["event_id"], 1)
        self.assertEqual(issue["dates_normalisees"], ["1755-05-26", "1755-05-27"])
        self.assertEqual([proof["id"] for proof in issue["preuves"]], [1, 2])
        self.assertEqual(issue["reason"], "dates_exactes_A_distinctes_meme_evenement")

    def test_audit_flags_A_A_divergence_even_with_year_only_event_date(self):
        conn = connection()
        conn.execute("UPDATE events SET date='1755' WHERE id=1")
        add_proof(conn, 1, event_id=1, claim="Parent SYNTHETIQUE : naissance 26 MAY 1755")
        add_proof(conn, 2, event_id=1, claim="Parent SYNTHETIQUE : naissance 27 MAY 1755")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["counts"].get("date_A_A_divergente"), 1)
        self.assertNotIn("date_A_divergente", report["counts"])
        self.assertEqual(report["total"], 1)

    def test_audit_ignores_multi_date_claim_for_A_A_divergence(self):
        conn = connection()
        conn.execute("UPDATE events SET kind='décès', date='10 FEB 1698', place='' WHERE id=1")
        add_proof(conn, 1, event_id=1,
                  claim="Parent SYNTHETIQUE : décès 10 FEB 1698 et inhumation 11 FEB 1698")
        add_proof(conn, 2, event_id=1, claim="Parent SYNTHETIQUE : décès 10 FEB 1698")
        report = cp.audit_connection(conn, Path("."))
        self.assertNotIn("date_A_A_divergente", report["counts"])
        self.assertEqual(report["total"], 0)

    def test_a_arbitration_target_requires_same_event_and_distinct_dates(self):
        proofs = [
            {"proof_id": 1, "claim": "Parent : naissance 26 MAY 1755", "notes": "« acte »"},
            {"proof_id": 2, "claim": "Parent : naissance 27 MAY 1755",
             "notes": "[CORRIGÉ PAR A n°1] « acte »"},
        ]
        target = cp.a_arbitration_target_proof(2, proofs[1]["claim"], proofs[1]["notes"],
                                               proofs, "naissance")
        self.assertIsNotNone(target)
        self.assertEqual(target["proof_id"], 1)
        self.assertIsNone(cp.a_arbitration_target_proof(
            2, proofs[1]["claim"], "[CORRIGÉ PAR A] « acte »", proofs, "naissance"))
        self.assertIsNone(cp.a_arbitration_target_proof(
            2, proofs[1]["claim"], "[CORRIGÉ PAR A n°99] « acte »", proofs, "naissance"))
        self.assertIsNone(cp.a_arbitration_target_proof(
            2, proofs[1]["claim"],
            "[CORRIGÉ PAR A n°1] « acte » [RÉFUTÉ PAR A n°1]", proofs, "naissance"))
        self.assertIsNone(cp.a_arbitration_target_proof(
            2, proofs[1]["claim"],
            "[CORRIGÉ PAR A n°1] « acte » [RÉFUTÉ PAR A]", proofs, "naissance"))
        same_date = [proofs[0], {"proof_id": 2, "claim": "Parent : naissance 1755-05-26",
                                "notes": "[CORRIGÉ PAR A n°1] « acte »"}]
        self.assertIsNone(cp.a_arbitration_target_proof(
            2, same_date[1]["claim"], same_date[1]["notes"], same_date, "naissance"))

    def test_audit_moves_explicit_A_arbitration_to_private_metadata(self):
        conn = connection()
        conn.execute("UPDATE events SET date='26 MAY 1755' WHERE id=1")
        add_proof(conn, 1, event_id=1, claim="Parent SYNTHETIQUE : naissance 26 MAY 1755")
        add_proof(conn, 2, event_id=1, claim="Parent SYNTHETIQUE : naissance 27 MAY 1755",
                  notes="[CORRIGÉ PAR A n°1] « acte du baptême »")
        report = cp.audit_connection(conn, Path("."))
        self.assertNotIn("date_A_divergente", report["counts"])
        self.assertNotIn("date_A_A_divergente", report["counts"])
        self.assertEqual(report["total"], 0)
        event_variant = report["dates_A_variantes_arbitrees"][0]
        self.assertEqual(event_variant["id"], 2)
        self.assertEqual(event_variant["arbitre_par_preuve_id"], 1)
        self.assertTrue(event_variant["prive"])
        pair_variant = report["dates_A_A_variantes_arbitrees"][0]
        self.assertEqual(pair_variant["event_id"], 1)
        self.assertEqual(pair_variant["preuve_id"], 2)
        self.assertEqual(pair_variant["arbitre_par_preuve_id"], 1)

    def test_audit_keeps_unmarked_third_A_proof_open(self):
        conn = connection()
        conn.execute("UPDATE events SET date='1755' WHERE id=1")
        add_proof(conn, 1, event_id=1, claim="Parent SYNTHETIQUE : naissance 26 MAY 1755")
        add_proof(conn, 2, event_id=1, claim="Parent SYNTHETIQUE : naissance 27 MAY 1755",
                  notes="[CORRIGÉ PAR A n°1] « acte »")
        add_proof(conn, 3, event_id=1, claim="Parent SYNTHETIQUE : naissance 27 MAY 1755")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["counts"].get("date_A_A_divergente"), 1)
        self.assertEqual(report["dates_A_A_variantes_arbitrees"], [])

    def test_audit_covers_multiple_marked_proofs_to_same_target(self):
        conn = connection()
        conn.execute("UPDATE events SET date='1755' WHERE id=1")
        add_proof(conn, 1, event_id=1, claim="Parent SYNTHETIQUE : naissance 26 MAY 1755")
        add_proof(conn, 2, event_id=1, claim="Parent SYNTHETIQUE : naissance 27 MAY 1755",
                  notes="[CORRIGÉ PAR A n°1] « acte »")
        add_proof(conn, 3, event_id=1, claim="Parent SYNTHETIQUE : naissance 27 MAY 1755",
                  notes="[CORRIGÉ PAR A n°1] « autre acte »")
        report = cp.audit_connection(conn, Path("."))
        self.assertNotIn("date_A_A_divergente", report["counts"])
        variant = report["dates_A_A_variantes_arbitrees"][0]
        self.assertEqual(len(variant["arbitrations"]), 2)
        self.assertEqual([item["preuve_id"] for item in variant["arbitrations"]], [2, 3])

    def test_audit_keeps_mixed_markers_without_id_open(self):
        scenarios = (
            ("[CORRIGÉ PAR A] « acte »", "[CORRIGÉ PAR A n°1] « acte »"),
            ("« acte »", "[CORRIGÉ PAR A n°1] « acte » [RÉFUTÉ PAR A]"),
        )
        for target_notes, source_notes in scenarios:
            with self.subTest(target_notes=target_notes, source_notes=source_notes):
                conn = connection()
                conn.execute("UPDATE events SET date='26 MAY 1755' WHERE id=1")
                add_proof(conn, 1, event_id=1, claim="Parent SYNTHETIQUE : naissance 26 MAY 1755",
                          notes=target_notes)
                add_proof(conn, 2, event_id=1, claim="Parent SYNTHETIQUE : naissance 27 MAY 1755",
                          notes=source_notes)
                report = cp.audit_connection(conn, Path("."))
                self.assertEqual(report["counts"].get("date_A_divergente"), 1)
                self.assertEqual(report["counts"].get("date_A_A_divergente"), 1)
                self.assertEqual(report["dates_A_variantes_arbitrees"], [])
                self.assertEqual(report["dates_A_A_variantes_arbitrees"], [])

    def test_audit_keeps_ambiguous_or_reciprocal_A_markers_open(self):
        for notes in ("[CORRIGÉ PAR A] « acte »", "[CORRIGÉ PAR A n°99] « acte »"):
            with self.subTest(notes=notes):
                conn = connection()
                conn.execute("UPDATE events SET date='26 MAY 1755' WHERE id=1")
                add_proof(conn, 1, event_id=1, claim="Parent SYNTHETIQUE : naissance 26 MAY 1755")
                add_proof(conn, 2, event_id=1, claim="Parent SYNTHETIQUE : naissance 27 MAY 1755",
                          notes=notes)
                report = cp.audit_connection(conn, Path("."))
                self.assertEqual(report["counts"].get("date_A_divergente"), 1)
                self.assertEqual(report["counts"].get("date_A_A_divergente"), 1)
                self.assertEqual(report["dates_A_variantes_arbitrees"], [])
                self.assertEqual(report["dates_A_A_variantes_arbitrees"], [])
        conn = connection()
        conn.execute("UPDATE events SET date='26 MAY 1755' WHERE id=1")
        add_proof(conn, 1, event_id=1, claim="Parent SYNTHETIQUE : naissance 26 MAY 1755",
                  notes="[RÉFUTÉ PAR A n°2] « acte »")
        add_proof(conn, 2, event_id=1, claim="Parent SYNTHETIQUE : naissance 27 MAY 1755",
                  notes="[CORRIGÉ PAR A n°1] « acte »")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["counts"].get("date_A_A_divergente"), 1)
        self.assertEqual(report["counts"].get("date_A_divergente"), 1)
        self.assertEqual(report["dates_A_variantes_arbitrees"], [])
        self.assertEqual(report["dates_A_A_variantes_arbitrees"], [])

    def test_year_divergence_compares_unbounded_canonical_claims_only(self):
        self.assertEqual(
            cp.year_divergence("ABT 1590", "naissance",
                               "Claude : naissance vers 1582/1600"),
            ((1590,), (1582, 1600)))
        self.assertEqual(
            cp.year_divergence("10 JUL 1721", "naissance",
                               "Nicolas : naissance 10 JUL 1725 Oudrenne, Grand-Est"),
            ((1721,), (1725,)))
        self.assertIsNone(cp.year_divergence(
            "1800", "naissance", "Parent : naissance 01 JAN 1800"))
        self.assertIsNone(cp.year_divergence(
            "ABT 1590", "naissance", "naissance vers 1582/1600"))
        self.assertIsNone(cp.year_divergence(
            "ABT 1590", "décès", "Claude : naissance vers 1582/1600"))
        for event_date, claim in (
                ("BEF 1752", "Parent : décès ABT 1756"),
                ("AFT 1688", "Parent : décès 1686"),
                ("1739", "Parent : décès BEF 27 JUN 1752"),
                ("1747", "Parent : décès avant le 17 février 1770"),
                ("BEF 1683", "Parent : décès antérieur au 29 décembre 1686")):
            with self.subTest(event_date=event_date, claim=claim):
                self.assertIsNone(cp.year_divergence(event_date, "décès", claim))

    def test_audit_flags_private_B_exact_and_year_divergences_without_A_duplication(self):
        conn = connection()
        conn.execute("UPDATE events SET date='ABT 1590' WHERE id=1")
        conn.execute("INSERT INTO events VALUES (2,1,'naissance','02 APR 1833','Lieu test')")
        add_proof(conn, 1, certainty="B", event_id=1,
                  claim="Parent SYNTHETIQUE : naissance vers 1582/1600")
        add_proof(conn, 2, certainty="B", event_id=2,
                  claim="Parent SYNTHETIQUE : naissance 01 APR 1833")
        add_proof(conn, 3, certainty="B", event_id=1,
                  claim="Parent SYNTHETIQUE : naissance BEF 12 FEB 1765")
        add_proof(conn, 4, certainty="A", event_id=2,
                  claim="Parent SYNTHETIQUE : naissance 01 APR 1833")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["counts"].get("date_B_divergente"), 2)
        self.assertEqual(report["counts"].get("date_A_divergente"), 1)
        self.assertEqual(report["total"], 3)
        years, exact = report["dates_B_divergentes"]
        self.assertTrue(years["prive"])
        self.assertEqual(years["event_years"], (1590,))
        self.assertEqual(years["preuve_years"], (1582, 1600))
        self.assertEqual(exact["event_date_normalisee"], "1833-04-02")
        self.assertEqual(exact["preuve_date_normalisee"], "1833-04-01")
        self.assertEqual([issue["id"] for issue in report["dates_A_divergentes"]], [4])

    def test_audit_links_B_divergence_to_same_event_and_related_A_proofs(self):
        conn = connection()
        conn.execute("UPDATE events SET date='ABT 1765' WHERE id=1")
        conn.execute("INSERT INTO events VALUES (2,1,'baptême','13 JAN 1751','Lieu test')")
        conn.execute("INSERT INTO persons VALUES (3,'Personne SANS A')")
        conn.execute("INSERT INTO events VALUES (3,3,'naissance','ABT 1800','Lieu test')")
        add_proof(conn, 1, certainty="B", event_id=1,
                  claim="Parent SYNTHETIQUE : naissance ABT 1750")
        add_proof(conn, 2, certainty="A", event_id=2,
                  claim="Parent SYNTHETIQUE : baptême 13 JAN 1751")
        add_proof(conn, 4, certainty="A", event_id=1,
                  claim="Parent SYNTHETIQUE : naissance ABT 1765")
        add_proof(conn, 3, certainty="B", event_id=3,
                  claim="Personne SANS A : naissance ABT 1750")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["counts"].get("date_B_divergente"), 2)
        self.assertEqual(report["total"], 2)
        related, isolated = report["dates_B_divergentes"]
        self.assertEqual([proof["proof_id"] for proof in
                          related["preuves_A_meme_evenement"]], [4])
        self.assertEqual([proof["proof_id"] for proof in
                          related["preuves_A_autres_evenements_personne"]], [2])
        self.assertTrue(related["a_proche"])
        self.assertEqual(isolated["preuves_A_meme_evenement"], [])
        self.assertEqual(isolated["preuves_A_autres_evenements_personne"], [])
        self.assertFalse(isolated["a_proche"])
        self.assertEqual([issue["id"] for issue in report["dates_B_avec_A_proche"]], [1])
        self.assertEqual([issue["id"] for issue in report["dates_B_sans_A_proche"]], [3])

    def test_b_arbitration_requires_an_explicit_A_marker(self):
        self.assertEqual(cp.b_variant_arbitration("[RÉFUTÉ PAR A n°11843] variante"),
                         "refutee_ou_corrigee_par_A")
        self.assertEqual(cp.b_variant_arbitration("[corrigé par A n°12202] variante"),
                         "refutee_ou_corrigee_par_A")
        self.assertEqual(cp.b_variant_arbitration("[COMPATIBLE AVEC A n°11992] nuit"),
                         "compatible_avec_A")
        self.assertEqual(cp.b_variant_arbitration("[RÉFUTÉ/CORRIGÉ PAR A n°16314] variante"),
                         "refutee_ou_corrigee_par_A")
        self.assertEqual(cp.b_variant_arbitration("[CORRIGÉ/RÉFUTÉ PAR A n°1] variante"),
                         "refutee_ou_corrigee_par_A")
        self.assertEqual(cp.b_variant_arbitration("[réfuté / corrigé par A n°7] variante"),
                         "refutee_ou_corrigee_par_A")
        self.assertIsNone(cp.b_variant_arbitration("Date réfutée par l'acte"))
        self.assertIsNone(cp.b_variant_arbitration(
            "[RÉFUTÉ par l'acte de décès : 12 APR 1824, et non 11 APR 1824]"))
        self.assertIsNone(cp.b_variant_arbitration("[ECART] à vérifier"))

    def test_arbitrated_B_variant_is_private_metadata_not_an_open_issue(self):
        conn = connection()
        add_proof(conn, 1, certainty="B", event_id=1,
                  claim="Parent SYNTHETIQUE : naissance ABT 1750",
                  notes="[RÉFUTÉ PAR A n°2] variante conservée pour traçabilité")
        add_proof(conn, 2, certainty="A", event_id=1,
                  claim="Parent SYNTHETIQUE : naissance 1800")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["total"], 0)
        self.assertNotIn("date_B_divergente", report["counts"])
        self.assertEqual(report["dates_B_divergentes"], [])
        self.assertEqual(len(report["dates_B_variantes_arbitrees"]), 1)
        issue = report["dates_B_variantes_arbitrees"][0]
        self.assertEqual(issue["type"], "date_B_variante_arbitree")
        self.assertEqual(issue["arbitration"], "refutee_ou_corrigee_par_A")
        self.assertTrue(issue["prive"])
        self.assertEqual([proof["proof_id"] for proof in
                          issue["preuves_A_meme_evenement"]], [2])

    def test_slash_arbitration_marker_keeps_same_strictness(self):
        proofs = [
            {"proof_id": 1, "claim": "Parent : naissance 26 MAY 1755", "notes": "« acte »"},
            {"proof_id": 2, "claim": "Parent : naissance 27 MAY 1755",
             "notes": "[RÉFUTÉ/CORRIGÉ PAR A n°1] « acte »"},
        ]
        target = cp.a_arbitration_target_proof(2, proofs[1]["claim"], proofs[1]["notes"],
                                               proofs, "naissance")
        self.assertIsNotNone(target)
        self.assertEqual(target["proof_id"], 1)
        self.assertIsNone(cp.a_arbitration_target_proof(
            2, proofs[1]["claim"], "[RÉFUTÉ/CORRIGÉ PAR A n°99] « acte »",
            proofs, "naissance"))
        self.assertIsNone(cp.a_arbitration_target_proof(
            2, proofs[1]["claim"],
            "[RÉFUTÉ/CORRIGÉ PAR A n°1] « acte » [CORRIGÉ PAR A n°1]",
            proofs, "naissance"))
        same_date = [proofs[0], {"proof_id": 2, "claim": "Parent : naissance 1755-05-26",
                                "notes": "[CORRIGÉ/RÉFUTÉ PAR A n°1] « acte »"}]
        self.assertIsNone(cp.a_arbitration_target_proof(
            2, same_date[1]["claim"], same_date[1]["notes"], same_date, "naissance"))
        self.assertIsNone(cp.a_arbitration_target_proof(
            2, proofs[1]["claim"], "[RÉFUTÉ par l'acte : 27 MAY 1755]",
            proofs, "naissance"))

    def test_audit_moves_slash_marked_A_arbitration_to_private_metadata(self):
        conn = connection()
        conn.execute("UPDATE events SET date='26 MAY 1755' WHERE id=1")
        add_proof(conn, 1, event_id=1, claim="Parent SYNTHETIQUE : naissance 26 MAY 1755")
        add_proof(conn, 2, event_id=1, claim="Parent SYNTHETIQUE : naissance 27 MAY 1755",
                  notes="[CORRIGÉ/RÉFUTÉ PAR A n°1] « acte du baptême »")
        report = cp.audit_connection(conn, Path("."))
        self.assertNotIn("date_A_divergente", report["counts"])
        self.assertNotIn("date_A_A_divergente", report["counts"])
        self.assertEqual(report["total"], 0)
        event_variant = report["dates_A_variantes_arbitrees"][0]
        self.assertEqual(event_variant["id"], 2)
        self.assertEqual(event_variant["arbitre_par_preuve_id"], 1)
        pair_variant = report["dates_A_A_variantes_arbitrees"][0]
        self.assertEqual(pair_variant["preuve_id"], 2)
        self.assertEqual(pair_variant["arbitre_par_preuve_id"], 1)

    def test_audit_moves_slash_marked_B_variant_to_private_metadata(self):
        conn = connection()
        add_proof(conn, 1, certainty="B", event_id=1,
                  claim="Parent SYNTHETIQUE : naissance ABT 1750",
                  notes="[RÉFUTÉ/CORRIGÉ PAR A n°2] variante conservée pour traçabilité")
        add_proof(conn, 2, certainty="A", event_id=1,
                  claim="Parent SYNTHETIQUE : naissance 1800")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["total"], 0)
        self.assertNotIn("date_B_divergente", report["counts"])
        self.assertEqual(len(report["dates_B_variantes_arbitrees"]), 1)
        issue = report["dates_B_variantes_arbitrees"][0]
        self.assertEqual(issue["id"], 1)
        self.assertEqual(issue["arbitration"], "refutee_ou_corrigee_par_A")
        self.assertTrue(issue["prive"])

    def test_audit_keeps_free_form_B_marker_open(self):
        conn = connection()
        add_proof(conn, 1, certainty="B", event_id=1,
                  claim="Parent SYNTHETIQUE : naissance ABT 1750",
                  notes="[RÉFUTÉ par l'acte de décès : 1800, et non 1750]")
        add_proof(conn, 2, certainty="A", event_id=1,
                  claim="Parent SYNTHETIQUE : naissance 1800")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["counts"].get("date_B_divergente"), 1)
        self.assertEqual(report["dates_B_variantes_arbitrees"], [])

    def test_place_divergence_accepts_compatible_precision_and_ignores_free_claims(self):
        compatible = [
            ("[Fictifalpha] - Fictifbeta, Fictifdepartement", "mariage", "06 FEB 1781",
             "Anne : mariage 06 FEB 1781 [Fictifalpha] - Fictifbeta, Fictifdepartement"),
            ("[Fictifalpha] - Fictifbeta, Fictifdepartement", "naissance", "21 SEP 1782",
             "Michel : naissance 21 SEP 1782 Fictifalpha (Fictifbeta)"),
            ("[Fictifalpha] - Fictifbeta, Fictifdepartement", "décès", "15 AUG 1821",
             "Joseph : décès 15 AUG 1821 Fictifbeta (acte n°23, âgé de 49 ans)"),
            ("[Fictifcimetiere] - Fictifbeta, Fictifdepartement", "inhumation", "27 FEB 1769",
             "Anne : inhumation 27 FEB 1769 cimetière du Fictifcimetiere"),
            ("Fictifbeta, Fictifdepartement", "mariage", "16 JUL 1771",
             "Mariage François x Catherine le 16 juillet 1771 à Fictifgamma"),
            ("Fictifbeta", "profession", None,
             "André : profession 12 FEB 1765 Fictifgamma"),
        ]
        for event_place, kind, event_date, claim in compatible:
            with self.subTest(claim=claim):
                self.assertIsNone(cp.place_divergence(event_place, kind, event_date, claim))

    def test_place_divergence_flags_distinct_hamlets_and_communes(self):
        cases = [
            ("Fictifalpha", "profession", None,
             "André : profession  Fictifbeta, Fictifdepartement, Fictifregion, France"),
            ("[Fictifalpha] - Fictifbeta, Fictifdepartement", "naissance", "05 JUN 1759",
             "Anne : naissance 05 JUN 1759 [Fictifgamma] - Fictifbeta, Fictifdepartement"),
            ("[Fictifalpha] - Fictifbeta, Fictifdepartement", "décès", "30 MAY 1828",
             "François : décès 30 MAY 1828 [Fictifalpha] - Fictifgamma, Fictifdepartement"),
        ]
        for event_place, kind, event_date, claim in cases:
            with self.subTest(claim=claim):
                gap = cp.place_divergence(event_place, kind, event_date, claim)
                self.assertIsNotNone(gap)
                self.assertEqual(gap[0], event_place)

    def test_audit_flags_private_place_divergence_only_for_canonical_A_claims(self):
        conn = connection()
        add_proof(conn, 1, certainty="A", event_id=1,
                  claim="Parent SYNTHETIQUE : naissance 1800 Autre lieu")
        add_proof(conn, 2, certainty="B", event_id=1,
                  claim="Parent SYNTHETIQUE : naissance 1800 Troisième lieu")
        add_proof(conn, 3, certainty="A", event_id=1, claim="Naissance autre part")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["counts"].get("lieu_A_divergent"), 1)
        self.assertEqual(report["total"], 1)
        issue = report["lieux_A_divergents"][0]
        self.assertTrue(issue["prive"])
        self.assertEqual(issue["id"], 1)
        self.assertEqual(issue["event_id"], 1)
        self.assertEqual(issue["event_place"], "Lieu test")
        self.assertEqual(issue["preuve_place"], "Autre lieu")

    def test_parental_union_review_requires_spouse_relation_and_parentage_mention(self):
        self.assertTrue(cp.parental_union_review("époux", "fils legitime et naturel"))
        self.assertTrue(cp.parental_union_review("époux", "fille légitime et naturelle"))
        self.assertTrue(cp.parental_union_review("époux", "filius legitimus"))
        self.assertFalse(cp.parental_union_review("parent", "fils legitime"))
        self.assertFalse(cp.parental_union_review("époux", "témoins nommés"))
        self.assertFalse(cp.parental_union_review(None, "fils legitime"))

    def test_audit_flags_private_parental_union_only_for_A_spouse_proof(self):
        conn = connection()
        conn.execute("INSERT INTO relations VALUES (2,1,2,'époux')")
        add_proof(conn, 1, certainty="A", event_id=None, relation_id=2,
                  notes="Acte lu : « fils legitime et naturel »")
        add_proof(conn, 2, certainty="B", event_id=None, relation_id=2,
                  notes="Acte lu : « fils legitime et naturel »")
        add_proof(conn, 3, certainty="A", event_id=None, relation_id=1,
                  notes="Acte lu : « fils legitime et naturel »")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["counts"].get("union_A_parental_a_verifier"), 1)
        self.assertEqual(report["total"], 1)
        issue = report["unions_A_parentales"][0]
        self.assertTrue(issue["prive"])
        self.assertEqual(issue["id"], 1)
        self.assertEqual(issue["relation_id"], 2)
        self.assertFalse(issue["mention_maries"])

    def test_death_bound_review_requires_short_opposing_note(self):
        self.assertEqual(
            cp.death_bound_review("décès", "André : décès BEF 12 FEB 1765",
                                  "« lorsque le susdit vivoit »"),
            "BEF_avec_mention_de_vie")
        self.assertEqual(
            cp.death_bound_review("décès", "André : décès AFT 12 FEB 1765", "Dit « feu »"),
            "AFT_avec_mention_de_deces")
        self.assertIsNone(cp.death_bound_review(
            "décès", "André : décès BEF 12 FEB 1765", "Dit « feu »"))
        self.assertIsNone(cp.death_bound_review(
            "naissance", "André : naissance BEF 12 FEB 1765", "« lorsque le susdit vivoit »"))
        self.assertIsNone(cp.death_bound_review(
            "décès", "André : décès BEF 12 FEB 1765",
            "« lorsque le susdit vivoit » " + "x" * 200))

    def test_audit_flags_private_death_bound_only_for_A_proof(self):
        conn = connection()
        conn.execute("UPDATE events SET kind='décès',date='BEF 12 FEB 1765' WHERE id=1")
        add_proof(conn, 1, certainty="A", event_id=1,
                  claim="Parent SYNTHETIQUE : décès BEF 12 FEB 1765",
                  notes="« lorsque le susdit vivoit »")
        add_proof(conn, 2, certainty="B", event_id=1,
                  claim="Parent SYNTHETIQUE : décès BEF 12 FEB 1765",
                  notes="« lorsque le susdit vivoit »")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["counts"].get("sens_deces_A_a_verifier"), 1)
        self.assertEqual(report["total"], 1)
        issue = report["sens_deces_A"][0]
        self.assertTrue(issue["prive"])
        self.assertEqual(issue["id"], 1)
        self.assertEqual(issue["reason"], "BEF_avec_mention_de_vie")

    def test_claim_person_ids_ignore_act_and_source_reference_numbers(self):
        self.assertEqual(cp.claim_person_ids(
            "Filiation Christian (n°3541) → Anne (n° 3533), acte n°37, image #4"),
            [3541, 3533])
        self.assertEqual(cp.claim_person_ids(
            "Personne nº12 ; source #8 ; cote n°25 ; registre n°9"), [12])
        self.assertEqual(cp.claim_person_ids("Acte n°37 et acte n°37"), [])

    def test_audit_flags_private_obsolete_and_unexpected_claim_person_ids(self):
        conn = connection()
        conn.execute("INSERT INTO persons VALUES (3,'Autre SYNTHETIQUE')")
        add_proof(conn, 1, certainty="B", event_id=None, relation_id=1,
                  claim="Filiation Parent (n°999) → Enfant (n°2)")
        add_proof(conn, 2, certainty="B", event_id=None, relation_id=1,
                  claim="Filiation Autre (n°3) → Enfant (n°2), acte n°37")
        add_proof(conn, 3, certainty="B", event_id=None, relation_id=1,
                  claim="Filiation Parent (n°1) → Enfant (n°2), acte n°37")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["counts"].get("claim_id_a_verifier"), 2)
        self.assertEqual(report["total"], 2)
        obsolete, unexpected = report["claims_ids_a_verifier"]
        self.assertTrue(obsolete["prive"])
        self.assertEqual(obsolete["obsolete_person_ids"], [999])
        self.assertEqual(obsolete["unexpected_relation_person_ids"], [999])
        self.assertEqual(unexpected["obsolete_person_ids"], [])
        self.assertEqual(unexpected["unexpected_relation_person_ids"], [3])
        self.assertEqual(unexpected["relation_person_ids"], [1, 2])

    def test_declared_age_patterns_reject_ambiguity(self):
        self.assertEqual(cp.declared_age("Nicolas : décès 07 JAN 1743 (70 ans)"), 70)
        self.assertEqual(cp.declared_age("Nicolas : décès, erat 70. annorum"), 70)
        self.assertEqual(cp.declared_age("Nicolas : death, aged 70 years"), 70)
        self.assertEqual(cp.declared_age("Nicolas : Tod, 70 Jahre"), 70)
        self.assertEqual(cp.declared_age("Nicolas : décès, ætatis suæ 70 ann:"), 70)
        self.assertIsNone(cp.declared_age("Décès à 70 ans ; témoin à 50 ans"))
        self.assertIsNone(cp.declared_age("Décès sans âge indiqué"))
        self.assertIsNone(cp.declared_age("Décès à 999 ans"))

    def test_declared_age_divergence_is_conservative(self):
        claim = "Nicolas : décès 07 JAN 1743 (%d ans)"
        self.assertEqual(cp.declared_age_divergence(
            "07 JAN 1743", "1676", claim % 70), (70, (66, 67)))
        for age in (66, 67, 68):
            with self.subTest(compatible=age):
                self.assertIsNone(cp.declared_age_divergence(
                    "07 JAN 1743", "1676", claim % age))
        self.assertEqual(cp.declared_age_divergence(
            "07 JAN 1743", "1676", claim % 69), (69, (66, 67)))
        for birth in ("ABT 1676", "BET 1672 AND 1676", "vers 1676"):
            with self.subTest(ignored_birth=birth):
                self.assertIsNone(cp.declared_age_divergence(
                    "07 JAN 1743", birth, claim % 70))
        self.assertIsNone(cp.declared_age_divergence(
            "1743", "1676", claim % 70))
        self.assertIsNone(cp.declared_age_divergence(
            "07 JAN 1743", "1676", "Nicolas : décès sans âge"))
        exact_claim = "Antoine : décès 06 JAN 1817 (%d ans)"
        self.assertIsNone(cp.declared_age_divergence(
            "06 JAN 1817", "13 APR 1747", exact_claim % 70))
        self.assertEqual(cp.declared_age_divergence(
            "06 JAN 1817", "13 APR 1747", exact_claim % 71), (71, (69, 69)))

    def test_audit_flags_private_declared_age_only_for_A_death(self):
        conn = connection()
        conn.execute("UPDATE events SET date='1676' WHERE id=1")
        conn.execute("INSERT INTO events VALUES (2,1,'décès','07 JAN 1743','Lieu test')")
        add_proof(conn, 1, event_id=2,
                  claim="Parent SYNTHETIQUE : décès 07 JAN 1743 (70 ans)")
        add_proof(conn, 2, certainty="B", event_id=2,
                  claim="Parent SYNTHETIQUE : décès 07 JAN 1743 (69 ans)")
        add_proof(conn, 3, event_id=2,
                  claim="Parent SYNTHETIQUE : décès 07 JAN 1743 (66 ans)")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["counts"].get("age_A_a_verifier"), 1)
        self.assertEqual(report["total"], 1)
        issue = report["ages_A_a_verifier"][0]
        self.assertTrue(issue["prive"])
        self.assertEqual(issue["id"], 1)
        self.assertEqual(issue["declared_age"], 70)
        self.assertEqual(issue["possible_ages"], (66, 67))
        self.assertEqual(issue["birth_event_ids"], [1])
        self.assertEqual(issue["birth_proof_levels"], ["B"])
        self.assertEqual(issue["tolerance_years"], 1)

    def test_audit_ignores_multiple_distinct_birth_dates(self):
        conn = connection()
        conn.execute("UPDATE events SET date='1676' WHERE id=1")
        conn.execute("INSERT INTO events VALUES (2,1,'naissance','1672','Autre lieu test')")
        conn.execute("INSERT INTO events VALUES (3,1,'décès','07 JAN 1743','Lieu test')")
        add_proof(conn, 1, event_id=3,
                  claim="Parent SYNTHETIQUE : décès 07 JAN 1743 (70 ans)")
        add_proof(conn, 2, certainty="B", event_id=2, claim="Naissance", notes="notice")
        report = cp.audit_connection(conn, Path("."))
        self.assertEqual(report["total"], 0)
        self.assertEqual(report["ages_A_a_verifier"], [])

    def test_cli_preserves_database_masks_private_details_and_writes_json(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            db_path = root / "synthetic.db"
            json_path = root / "audit.json"
            conn = sqlite3.connect(db_path)
            seed(conn)
            add_proof(conn, 1, notes="Déduit de fils légitime")
            conn.execute("INSERT INTO events VALUES (2,2,'décès','1900','Lieu privé synthétique')")
            conn.commit()
            conn.close()
            before = hashlib.sha256(db_path.read_bytes()).hexdigest()
            output = io.StringIO()
            with contextlib.redirect_stdout(output):
                status = cp.main([str(db_path), "--json", str(json_path)])
            after = hashlib.sha256(db_path.read_bytes()).hexdigest()
            self.assertEqual(status, 0)
            self.assertEqual(before, after)
            self.assertNotIn("Lieu privé synthétique", output.getvalue())
            report = json.loads(json_path.read_text(encoding="utf-8"))
            self.assertEqual(report["counts"].get("deduction_en_A"), 1)
            self.assertEqual(report["counts"].get("evenement_sans_preuve"), 1)
            self.assertIn("Lieu privé synthétique", json_path.read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
