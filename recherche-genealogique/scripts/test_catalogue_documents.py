"""Tests du catalogue autonome du skill, sur des bases fictives uniquement."""
import hashlib
import io
import json
import os
import sqlite3
import tempfile
import unittest
import zipfile
from contextlib import redirect_stdout
from pathlib import Path

import catalogue_documents as catalogue


class CatalogueDocumentsTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name) / "travail" / "documents.db"
        self.base.parent.mkdir()
        connexion = sqlite3.connect(self.base)
        connexion.executescript(catalogue.SCHEMA)
        connexion.executemany(
            "INSERT INTO documents(cle,depot,serie,titre,cote,debut,fin,statut) VALUES (?,?,?,?,?,?,?,?)",
            [
                ("doc1", "AD12", "notaires", "CARRIER Etienne", "3E3871", "1703", "1711", "partiel"),
                ("doc2", "AD12", "notaires", "Autre", "3E0001", "1800", "1801", "a_lire"),
                ("doc3", "AD57", "registres", "Hélène MARTIN", "REG1", "1750", "1751", "lu"),
            ],
        )
        connexion.execute(
            "INSERT INTO vues(cle,vue,texte,nature,lecteur) VALUES ('doc1',5,?1,'index','test')",
            ("mariage Hélène DU PORT",),
        )
        connexion.execute(
            "INSERT INTO vues(cle,vue,texte,nature,lecteur) VALUES ('doc3',1,?1,'ocr','test')",
            ("mention OCR déjà enregistrée",),
        )
        connexion.commit()
        connexion.close()

    def test_lecture_est_reellement_en_mode_ro(self):
        with catalogue.closing(catalogue.ouvrir(self.base)) as connexion:
            with self.assertRaises(sqlite3.OperationalError):
                connexion.execute("INSERT INTO documents(cle,depot,titre) VALUES ('x','X','X')")

    def test_recherche_reutilise_les_textes_et_ignore_les_accents(self):
        with catalogue.closing(catalogue.ouvrir(self.base)) as connexion:
            lignes = catalogue.chercher(connexion, ["helene", "port"])
            self.assertEqual(len(lignes), 1)
            self.assertEqual(lignes[0][0], "doc1")
            self.assertEqual(lignes[0][4], 5)
            lignes = catalogue.chercher(connexion, ["3e3871"])
            self.assertEqual(len(lignes), 1)
            self.assertIsNone(lignes[0][4])
            lignes = catalogue.chercher(connexion, ["ocr", "deja"])
            self.assertEqual(len(lignes), 1)
            self.assertEqual(lignes[0][5], "ocr")

    def test_a_lire_filtre_depot_et_annee(self):
        with catalogue.closing(catalogue.ouvrir(self.base)) as connexion:
            self.assertEqual(len(catalogue.a_lire(connexion, depot="ad12", annee=1703)), 1)
            self.assertEqual(len(catalogue.a_lire(connexion, depot="AD12")), 2)

    def test_import_negatif_et_upsert_sans_effacer(self):
        entree = Path(self.tmp.name) / "lecture.jsonl"
        entree.write_text(
            json.dumps({"cle": "doc2", "vue": 1, "lecteur": "test"}, ensure_ascii=False)
            + "\n"
            + json.dumps({"cle": "doc1", "note": "note nouvelle"}, ensure_ascii=False)
            + "\n",
            encoding="utf-8",
        )
        with catalogue.closing(catalogue.ouvrir(self.base, ecriture=True)) as connexion:
            catalogue.importer(connexion, entree)
            texte = connexion.execute("SELECT texte FROM vues WHERE cle='doc2' AND vue=1").fetchone()[0]
            self.assertIsNone(texte)
            note = connexion.execute("SELECT note FROM documents WHERE cle='doc1'").fetchone()[0]
            self.assertEqual(note, "note nouvelle")
            journal = connexion.execute(
                "SELECT agent, resultat FROM journal_documents ORDER BY id"
            ).fetchall()
            self.assertEqual(journal, [("script", "aucun_resultat"), ("script", "document")])

    def test_import_autonome_exige_confirmation_puis_sauvegarde_et_journal(self):
        entree = Path(self.tmp.name) / "autonome.jsonl"
        entree.write_text(
            json.dumps({"cle": "doc2", "vue": 1, "lecteur": "test"}) + "\n",
            encoding="utf-8",
        )
        with self.assertRaises(ValueError):
            catalogue.executer_import(self.base, entree, "agent-autonome", False)
        with catalogue.closing(catalogue.ouvrir(self.base)) as connexion:
            self.assertIsNone(
                connexion.execute("SELECT 1 FROM vues WHERE cle='doc2' AND vue=1").fetchone()
            )
        copie = catalogue.executer_import(self.base, entree, "agent-autonome", True)
        self.assertTrue(copie.is_file())
        with catalogue.closing(catalogue.ouvrir(self.base)) as connexion:
            self.assertIsNotNone(
                connexion.execute("SELECT 1 FROM vues WHERE cle='doc2' AND vue=1").fetchone()
            )
            journal = connexion.execute(
                "SELECT agent, resultat FROM journal_documents"
            ).fetchone()
            self.assertEqual(journal, ("agent-autonome", "aucun_resultat"))

    def test_import_accepte_un_fichier_local_hors_du_catalogue(self):
        with tempfile.TemporaryDirectory() as autre_dossier:
            image = Path(autre_dossier) / "image.jpg"
            contenu = b"image hors du catalogue"
            image.write_bytes(contenu)
            attendu = hashlib.sha256(contenu).hexdigest()
            self.assertEqual(
                catalogue.sha256_fichier(self.base, str(image)), attendu
            )
            relatif = os.path.relpath(
                image, catalogue._racine_catalogue(self.base)
            )
            self.assertEqual(catalogue.sha256_fichier(self.base, relatif), attendu)

            entree = Path(self.tmp.name) / "hors-catalogue.jsonl"
            entree.write_text(
                json.dumps(
                    {"cle": "doc2", "vue": 2, "fichier": str(image)}
                )
                + "\n",
                encoding="utf-8",
            )
            with catalogue.closing(
                catalogue.ouvrir(self.base, ecriture=True)
            ) as connexion:
                catalogue.importer(connexion, entree)
                registre = connexion.execute(
                    "SELECT fichier, sha256 FROM vues WHERE cle='doc2' AND vue=2"
                ).fetchone()
            self.assertEqual(registre, (str(image), attendu))

    def test_sha256_refuse_une_url_et_un_fichier_inexistant(self):
        with self.assertRaisesRegex(ValueError, "url_image"):
            catalogue.sha256_fichier(self.base, "https://example.invalid/image.jpg")
        with self.assertRaises(FileNotFoundError):
            catalogue.sha256_fichier(self.base, "travail/absent.jpg")

    def test_import_image_dans_un_zip_et_archive_du_document(self):
        racine = Path(self.tmp.name)
        with zipfile.ZipFile(racine / "r.zip", "w") as contenu:
            contenu.writestr("Livret.jpg", b"image")
        (racine / "lot.7z").write_bytes(b"7z")
        lignes = [
            {"cle": "doc2", "archive": str(racine / "r.zip")},
            {"cle": "doc2", "vue": 1, "fichier": f"{racine / 'r.zip'}!/Livret.jpg"},
            {"cle": "doc2", "vue": 2, "fichier": f"{racine / 'lot.7z'}!/b.jpg"},
        ]
        jsonl = racine / "lot.jsonl"
        jsonl.write_text("\n".join(json.dumps(l) for l in lignes), encoding="utf-8")
        with catalogue.closing(sqlite3.connect(self.base)) as base:
            catalogue.importer(base, jsonl)
            self.assertEqual(
                base.execute("SELECT sha256 FROM vues WHERE cle='doc2' ORDER BY vue").fetchall(),
                [(hashlib.sha256(b"image").hexdigest(),), (None,)],
            )
            self.assertEqual(
                base.execute("SELECT cle_document, type FROM document_acces").fetchall(),
                [("doc2", "archive")],
            )
            with self.assertRaises(FileNotFoundError):
                catalogue.sha256_fichier(base, f"{racine / 'r.zip'}!/absente.jpg")

    def test_chemins_reseau_refuses(self):
        with catalogue.closing(catalogue.ouvrir(self.base)) as base:
            for chemin in (r"\\serveur\p\a.zip", "//serveur/p/a.zip", r"\\?\UNC\serveur\p\a.zip"):
                with self.assertRaisesRegex(ValueError, "réseau"):
                    catalogue.sha256_fichier(base, chemin + "!/b.jpg")
                with self.assertRaisesRegex(ValueError, "réseau"):
                    catalogue.noter_archive(base, "doc2", chemin)

    def test_cli_accepte_base_et_json(self):
        sortie = io.StringIO()
        with redirect_stdout(sortie):
            code = catalogue.main(["--base", str(self.base), "--json", "chercher", "du", "port"])
        self.assertEqual(code, 0)
        lignes = json.loads(sortie.getvalue())
        self.assertEqual(len(lignes), 1)
        self.assertEqual(lignes[0][0], "doc1")


if __name__ == "__main__":
    unittest.main()
