"""Default masking, remarriages, identifiers and full round trip. Fictitious data only."""
import contextlib
import io
import sqlite3
import sys
import tempfile
import unittest
from collections import Counter
from datetime import date
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parent))
import gedcom_export as ge  # noqa: E402
import gedcom_import as gi  # noqa: E402
import i18n  # noqa: E402
from gedcom_texte import build_families, identifiants, ligne_note, mariages_par_famille  # noqa: E402

SCHEMA = Path(__file__).parent / "schema.sql"
NE_VIVANT = str(date.today().year - 10)


def nouvelle_base(chemin):
    conn = sqlite3.connect(chemin)
    conn.row_factory = sqlite3.Row
    conn.executescript(SCHEMA.read_text(encoding="utf-8"))
    return conn


def remplir(conn):
    """Paul marié deux fois (1800 Anne, 1810 Berthe) ; Zoé, enfant vivante, au bout d'une branche."""
    q = conn.execute
    for pid, gid, full, given, sur, sex, notes in (
            (1, None, "Paul FICTIF", "Paul", "Fictif", "M", "Ligne un\nLigne deux"),
            (2, "@I1@", "Anne ESSAI", "Anne", "Essai", "F", None),
            (3, "@I3@", "Berthe MODELE", "Berthe", "Modele", "F", None),
            (4, "@I4@", "Jean FICTIF (dit le Grand)", "Jean", "Fictif", "M", None),
            (5, "@I5@", "Zoé VIVANTE", "Zoé Marie", "Vivante", "F", None),
            (6, None, "Luce AUTRE", "Luce", "Autre", "F", None), (7, None, "Marc (ou / Mark) FICTIF", "Marc (ou / Mark)", "Fictif", "M", None)):
        q("INSERT INTO persons(id,gedcom_id,full_name,given_names,surname,sex,notes) VALUES (?,?,?,?,?,?,?)",
          (pid, gid, full, given, sur, sex, notes))
    q("INSERT INTO sources(id,label,reference,url,local_file,consulted) VALUES "
      "(7,'Registre fictif','1 E 1','https://exemple.invalid/a','a.png; b.png','2026-01-02')")
    for eid, pid, kind, jour, lieu, details in (
            (1, 1, "naissance", "1775", "Ici", "Texte" + " long" * 80),
            (2, 1, "mariage", "1800", "Ici", "détail de Paul"), (3, 2, "mariage", "1800", "Ici", "détail d'Anne"),
            (4, 1, "mariage", "1810", "Là", None), (5, 3, "mariage", "1810", "Là", None),
            (6, 4, "profession", None, None, "tisserand"), (7, 4, "naissance", "1801", "Ici", None),
            (8, 5, "naissance", NE_VIVANT, "Ailleurs", None), (9, 4, "testament", "1850", "Ici", None),
            (10, 2, "décès", "1809", "Ici", None), (11, 3, "décès", "1840", "Ici", None),
            (12, 1, "décès", "1845", "Ici", None), (13, 4, "décès", "1880", "Ici", None),
            (14, 6, "décès", "1885", "Ici", None), (15, 7, "décès", "1890", "Ici", None)):
        q("INSERT INTO events(id,person_id,kind,date,place,details) VALUES (?,?,?,?,?,?)",
          (eid, pid, kind, jour, lieu, details))
    for rid, a, b, kind in ((1, 1, 2, "époux"), (2, 1, 3, "époux"), (3, 1, 4, "parent"), (4, 2, 4, "parent"),
                            (5, 4, 5, "parent"),
                            (6, 4, 7, "parent"), (7, 6, 7, "parent")):  # 4 et 6 : parents sans union
        q("INSERT INTO relations(id,person_a,person_b,kind) VALUES (?,?,?,?)", (rid, a, b, kind))
    for claim, ev, rel, src, cert, reader, notes in (
            ("né en 1775", 1, None, 7, "A", "Claude", "Transcription\nsur deux lignes"),
            ("mariage Paul", 2, None, 7, "A", "Claude", None), ("mariage Anne", 3, None, 7, "B", None, None),
            ("mariage 2", 4, None, None, "C", "x", None), ("réfuté", 7, None, 7, "B", "y", "[RÉFUTÉ] faux"),
            ("filiation père", None, 3, 7, "A", "Claude", None), ("filiation mère", None, 4, 7, "C", "z", None),
            ("couple", None, 1, 7, "B", "z", None), ("sans attache", None, None, 7, "B", "z", None)):
        q("INSERT INTO evidence(claim,event_id,relation_id,source_id,certainty,reader,notes) "
          "VALUES (?,?,?,?,?,?,?)", (claim, ev, rel, src, cert, reader, notes))
    conn.commit()


def photo(conn):
    """Le contenu de la base, sans les numéros internes."""
    n = {r["id"]: r["full_name"] for r in conn.execute("SELECT * FROM persons")}
    lire = conn.execute
    return {
        "personnes": Counter(tuple(r) for r in lire(
            "SELECT full_name,given_names,surname,sex,notes FROM persons")),
        "événements": Counter((n[r[0]], *tuple(r)[1:]) for r in lire(
            "SELECT person_id,kind,date,place,details FROM events")),
        "relations": Counter((r[2], *(sorted((n[r[0]], n[r[1]])) if r[2] == "époux" else (n[r[0]], n[r[1]])))
                             for r in lire("SELECT person_a,person_b,kind FROM relations")),
        "sources": Counter(tuple(r) for r in lire(
            "SELECT label,reference,url,local_file,consulted FROM sources WHERE local_file NOT LIKE '%.ged'")),
        "preuves": Counter(tuple(r) for r in lire(
            "SELECT v.claim,v.certainty,v.reader,v.notes,s.label,e.kind,e.date,r.kind FROM evidence v "
            "LEFT JOIN sources s ON s.id=v.source_id LEFT JOIN events e ON e.id=v.event_id "
            "LEFT JOIN relations r ON r.id=v.relation_id")),
    }


class AllerRetour(unittest.TestCase):
    def setUp(self):
        i18n.set_language("fr")
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)
        self.db = self.dir / "a.db"
        self.conn = nouvelle_base(self.db)
        self.addCleanup(self.conn.close)
        remplir(self.conn)

    def commande(self, module, *args):
        sortie, erreur = io.StringIO(), io.StringIO()
        with mock.patch.object(sys, "argv", ["x", *map(str, args), "--lang", "fr"]), \
                contextlib.redirect_stdout(sortie), contextlib.redirect_stderr(erreur):
            code = module.main()
        return code, sortie.getvalue() + erreur.getvalue()

    def base_neuve(self, nom="b.db"):
        conn = nouvelle_base(self.dir / nom)
        self.addCleanup(conn.close)
        return conn

    def famille(self, texte, i):
        return texte.split(f"0 @F{i}@ FAM\n")[1].split("\n0 ")[0]

    def test_vivants_masques_par_defaut(self):
        for options in ((), ("--complet",)):
            ged = self.dir / "m.ged"
            code, dit = self.commande(ge, self.db, ged, *options)
            texte = ged.read_text(encoding="utf-8")
            self.assertEqual(code, 0, dit)
            self.assertNotIn("Vivante", texte)
            self.assertNotIn(NE_VIVANT, texte)
        self.commande(ge, self.db, ged, "--vivants")
        self.assertIn("Vivante", ged.read_text(encoding="utf-8"))

    def test_note_nommant_un_vivant(self):
        for note in ("Grand-père de VIVANTE Zoé", "voir zoe  vivante", "photo VIVANTE-Zoé_2020.jpg"):
            self.conn.execute("UPDATE persons SET notes=? WHERE id=1", (note,))
            self.conn.commit()
            ge.export_simple(self.conn, self.dir / "n.ged")
            self.assertNotIn("oé", (self.dir / "n.ged").read_text(encoding="utf-8"), note)

    def test_fuite_refusee_sans_fichier(self):
        ged = self.dir / "f.ged"
        self.conn.execute("UPDATE persons SET notes='avec Zoé VIVANTE' WHERE id=1")
        self.conn.commit()
        with mock.patch("gedcom_masque.Masque.texte", lambda self, t: t or ""):
            code, dit = self.commande(ge, self.db, ged)
        self.assertEqual(code, 1)
        self.assertIn("INDI/NOTE", dit)
        self.assertNotIn("VIVANTE", dit)
        self.assertEqual([p.name for p in self.dir.glob("f.ged*")], [])

    def test_remariage_chacun_sa_date(self):
        ged = self.dir / "r.ged"
        for exporter in (lambda: ge.export_simple(self.conn, ged),
                         lambda: ge.export_complet(self.conn, self.db, ged, True, False)):
            exporter()
            texte = ged.read_text(encoding="utf-8")
            self.assertEqual([t for t in self.famille(texte, 1).split("\n") if "DATE" in t], ["2 DATE 1800"])
            self.assertEqual([t for t in self.famille(texte, 2).split("\n") if "DATE" in t], ["2 DATE 1810"])

    def test_mariage_ambigu_reste_sur_la_personne(self):
        self.conn.execute("DELETE FROM events WHERE id IN (2, 3)")
        self.conn.execute("INSERT INTO events(id,person_id,kind,date) VALUES (50,1,'mariage','1799')")
        self.conn.commit()
        lecture = ge.Lecture(self.conn, ge.Masque(self.db, False))
        self.assertEqual(lecture.mariages_restants, {50})
        self.assertEqual([[e["id"] for e in g] for g in lecture.mariages[2]], [[4, 5]])
        self.assertNotIn(1, lecture.mariages)

    def test_identifiants_uniques(self):
        personnes = {r["id"]: r for r in self.conn.execute("SELECT * FROM persons")}
        refs = identifiants(personnes)
        self.assertEqual(len(set(refs.values())), len(personnes))
        self.assertEqual(refs[2], "@I1@")  # l'identifiant d'origine est gardé
        self.assertNotEqual(refs[1], "@I1@")

    def test_aller_retour_sans_perte(self):
        ged = self.dir / "c.ged"
        self.conn.execute("INSERT INTO events(id,person_id,kind,date,place) VALUES (60,3,'mariage','1810','Là')")
        self.conn.execute("INSERT INTO evidence(claim,event_id,certainty) VALUES ('mariage en double',60,'B')")
        self.conn.commit()
        self.assertEqual(self.commande(ge, self.db, ged, "--complet", "--vivants")[0], 0)
        neuve = self.base_neuve()
        code, dit = self.commande(gi, ged, self.dir / "b.db", "--restaurer")
        self.assertEqual(code, 0, dit)
        avant, apres = photo(self.conn), photo(neuve)
        for table in avant:
            if table == "personnes":  # seule perte connue : la barre oblique, interdite dans un nom GEDCOM
                avant[table] = Counter({(k[0], k[1].replace("/", "-"), *k[2:]): n for k, n in avant[table].items()})
            self.assertEqual(avant[table], apres[table], table)

    def test_sans_restaurer_tout_est_b(self):
        ged = self.dir / "c.ged"
        self.commande(ge, self.db, ged, "--complet", "--vivants")
        neuve = self.base_neuve()
        code, dit = self.commande(gi, ged, self.dir / "b.db")
        self.assertEqual(code, 0, dit)
        self.assertIn("--restaurer", dit)
        self.assertEqual({r[0] for r in neuve.execute("SELECT certainty FROM evidence")}, {"B"})

    def test_refutee_quay_zero(self):
        ged = self.dir / "q.ged"
        ge.export_complet(self.conn, self.db, ged, False, False)
        bloc = ged.read_text(encoding="utf-8").split("2 DATE 1801")[1].split("\n1 ")[0]
        self.assertIn("3 QUAY 0", bloc)
        self.assertIn("3 _CERT B", bloc)

    def test_imports_refuses_sans_rien_ecrire(self):
        neuve = self.base_neuve()
        cas = {"pas un gedcom": (), "0 @I1@ INDI\n0 @I1@ INDI\n": (),
               "0 HEAD\n1 SOUR Geneanet\n0 @I1@ INDI\n1 NAME A /B/\n": ("--restaurer",)}
        for texte, options in cas.items():
            (self.dir / "x.ged").write_text(texte, encoding="utf-8")
            self.assertEqual(self.commande(gi, self.dir / "x.ged", self.dir / "b.db", *options)[0], 1, texte)
            self.assertEqual(neuve.execute("SELECT (SELECT COUNT(*) FROM persons)+(SELECT COUNT(*) FROM sources)")
                             .fetchone()[0], 0)
        (self.dir / "x.ged").write_text("0 @I1@ INDI\n1 NAME A /B/\n", encoding="utf-8")
        self.assertEqual(self.commande(gi, self.dir / "x.ged", self.db)[0], 1)  # base déjà remplie
        self.assertEqual(self.commande(gi, self.dir / "x.ged", self.db, "--ajouter")[0], 0)

    def test_gedcom_tiers(self):
        (self.dir / "t.ged").write_text(
            "0 HEAD\n1 SOUR Geneanet\n0 @S1@ SOUR\n1 TITL Registre\n0 @I1@ INDI\n1 NAME Luc /Test/\n"
            "1 NOTE un\n1 NOTE deux\n1 BIRT\n2 DATE 1700\n2 NOTE à l'aube\n2 SOUR @S1@\n3 PAGE 12\n3 QUAY 3\n"
            "1 EVEN\n2 TYPE serment\n1 _BIDON x\n0 TRLR\n", encoding="utf-8")
        neuve = self.base_neuve()
        code, dit = self.commande(gi, self.dir / "t.ged", self.dir / "b.db")
        self.assertEqual(code, 0, dit)
        self.assertIn("INDI._BIDON (1)", dit)
        preuve = neuve.execute("SELECT v.certainty, v.notes, s.label, e.details FROM evidence v JOIN sources s "
                               "ON s.id=v.source_id JOIN events e ON e.id=v.event_id WHERE e.kind='naissance'").fetchone()
        self.assertEqual((preuve[0], preuve[2], preuve[3]), ("B", "Registre", "à l'aube"))
        self.assertIn("12", preuve[1])
        self.assertEqual(neuve.execute("SELECT notes FROM persons").fetchone()[0], "un\ndeux")
        self.assertEqual(neuve.execute("SELECT COUNT(*) FROM events WHERE kind='serment'").fetchone()[0], 1)

    def test_lignes_longues(self):
        for texte in ("mot " * 200, "x" * 700, "a\n\nb", "  retrait\n    gardé"):
            racine = gi.parse_records("\n".join(["0 @I1@ INDI", *ligne_note(1, "NOTE", texte)]))
            self.assertEqual(gi.first(racine[0], "NOTE"), texte.strip())
            self.assertTrue(all(len(x) <= 255 for x in ligne_note(1, "NOTE", texte)))


if __name__ == "__main__":
    unittest.main()
