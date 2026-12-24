#!/usr/bin/env python3
"""Tests de geneanet_maj.py : aucun accès réseau, aucune donnée familiale réelle."""
import contextlib
import gc
import io
import sqlite3
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import gedcom_import
import geneanet_maj as gm
import init_db

GW = """encoding: utf-8
gwplus

fam DUPONT Jean #apubl #occu Laboureur #src Arbre_X ~1750 od +4/7/1775 #mp Ville,_France #ms Arbre_X MARTIN Marie #apubl 1755 od
comm mariage après dispense
fevt
#marr 4/7/1775 #p Ville,_France #s Arbre_X
end fevt
beg
- h Jean.1 #apubl 1776 od
- f Rose #apriv 1780 1850
end

notes DUPONT Jean
beg
Une note  avec deux espaces
end notes

pevt DUPONT Jean
#birt ~1750
#deat
end pevt

pevt DUPONT Jean.1
#birt 1776
#deat
end pevt

pevt DUPONT Rose
#birt 1780
note selon la famille
#deat 1850
end pevt

pevt MARTIN Marie
#birt 1755
#deat
end pevt

fam PETIT Paul #apubl 1700 od + ? ? #apriv 0 od
beg
- f Anne #apubl 1730 od
end

pevt PETIT Paul
#birt 1700
#deat
end pevt

pevt PETIT Anne
#birt 1730
#deat
end pevt

fam ? ?.0 + #noment ? ?.0
beg
- f Isolée SEULE #apubl ~1630 od
end
"""

GED = """0 HEAD
0 @I1@ INDI
1 NAME Jean /DUPONT/
1 SEX M
1 OCCU Laboureur
1 BIRT
2 DATE ABT 1750
1 DEAT Y
0 @I2@ INDI
1 NAME Marie /MARTIN/
1 SEX F
1 BIRT
2 DATE 1755
1 DEAT Y
0 @I3@ INDI
1 NAME Jean /DUPONT/
1 SEX M
1 BIRT
2 DATE 1776
1 DEAT Y
0 @I4@ INDI
1 NAME Rose /DUPONT/
1 SEX F
1 BIRT
2 DATE 1780
1 DEAT
2 DATE 1850
0 @I5@ INDI
1 NAME Paul /PETIT/
1 SEX M
1 BIRT
2 DATE 1700
1 DEAT Y
0 @I6@ INDI
1 NAME ? /?/
1 SEX F
0 @I7@ INDI
1 NAME Anne /PETIT/
1 SEX F
1 BIRT
2 DATE 1730
1 DEAT Y
0 @I8@ INDI
1 NAME Isolée /SEULE/
1 SEX F
1 BIRT
2 DATE ABT 1630
1 DEAT Y
0 @F1@ FAM
1 MARR
2 DATE 04 JUL 1775
2 PLAC Ville, France
2 SOUR Arbre X
1 HUSB @I1@
1 WIFE @I2@
1 CHIL @I3@
1 CHIL @I4@
0 @F2@ FAM
1 HUSB @I5@
1 WIFE @I6@
1 CHIL @I7@
0 TRLR
"""


class GeneanetMajTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.dir = Path(folder.name)
        self.gw, self.ged, self.db = (self.dir / n for n in ("arbre.gw", "arbre.ged", "base.db"))
        self.gw.write_bytes(GW.encode())
        self.ged.write_bytes(GED.encode())
        for module, args in ((init_db, [str(self.db)]), (gedcom_import, [str(self.ged), str(self.db)])):
            self.run_main(module, args)
        self.ids = {g: i for i, g in self.sql("SELECT id, gedcom_id FROM persons")}

    def run_main(self, module, args):
        out = io.StringIO()
        with mock.patch.object(sys, "argv", ["outil", "--lang", "fr"] + args), \
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            code = module.main()
        gc.collect()  # init_db laisse sa connexion au ramasse-miettes ; Windows refuse sinon d'effacer la base
        return code, out.getvalue()

    def sql(self, query, *values):
        conn = sqlite3.connect(self.db)
        with contextlib.closing(conn), conn:
            cursor = conn.execute(query, values)
            return cursor.fetchall() if cursor.description else cursor.lastrowid

    def person(self, given, surname, sex):
        return self.sql("INSERT INTO persons(full_name, given_names, surname, sex) VALUES (?,?,?,?)",
                        f"{given} {surname}", given, surname, sex)

    def link(self, a, b, kind):
        return self.sql("INSERT INTO relations(person_a, person_b, kind) VALUES (?,?,?)", a, b, kind)

    def proof(self, event, level, label, notes=None):
        source = self.sql("INSERT INTO sources(label, url) VALUES (?, 'https://exemple.org/1')", label)
        self.sql("INSERT INTO evidence(claim, event_id, source_id, certainty, reader, notes) VALUES ('x',?,?,?,'t',?)",
                 event, source, level, notes)

    def build(self):
        text, update, problems = gm.build(self.db, self.gw, self.ged)
        self.assertEqual(problems, [])
        return text, update

    def test_sans_changement_le_fichier_est_identique(self):
        self.assertEqual(self.build()[0], GW)

    def test_dates(self):
        for value, expected in (("10 SEP 1796", "10/9/1796"), ("ABT 1750", "~1750"), ("BEF MAR 1700", "<3/1700"),
                                ("BET 1700 AND 04 JUL 1705", "1700..4/7/1705"), (None, ""), ("un jour", None)):
            self.assertEqual(gm.gw_date(value), expected)

    def test_texte(self):
        for value in ("Ville, France", "[Lieu-dit] - Ville", "a_b\\c", "Élise", "1er rang"):
            self.assertEqual(gm.decode(gm.encode(value)), value)
        self.assertNotIn(" ", gm.encode("deux  mots"))

    def test_nouveaux_parents(self):
        father, mother = self.person("Pierre", "DUPONT", "M"), self.person("Anne", "PETIT", "F")
        self.link(father, mother, "union")
        for parent in (father, mother):
            self.link(parent, self.ids["@I1@"], "parent")
        text, update = self.build()
        self.assertIn("fam DUPONT Pierre #apubl od + PETIT Anne.1 #apubl od\nbeg\n- h Jean #apubl", text)
        self.assertIn("fam DUPONT Jean +4/7/1775", text)       # décrit une seule fois, chez ses parents
        self.assertEqual(len(update.report["added"]), 2)
        self.assertIn("- f Rose #apriv 1780 1850", text)       # confidentialité conservée

    def test_lieu_commun_non_herite_par_un_nouvel_enfant(self):
        self.gw.write_bytes(GW.replace("comm mariage", "cbp Ville,_France\ncomm mariage")
                            .replace("#birt 1776", "#birt 1776 #p Ville,_France")
                            .replace("#birt 1780", "#birt 1780 #p Ville,_France").encode())
        self.assertIn("cbp Ville", self.build()[0])            # rien n'a changé : ligne conservée
        child = self.person("Luc", "DUPONT", "M")
        for parent in ("@I1@", "@I2@"):
            self.link(self.ids[parent], child, "parent")
        text, _ = self.build()
        self.assertNotIn("cbp Ville", text)
        self.assertIn("- h Jean.1 #apubl 1776 #bp Ville,_France od\n", text)
        self.assertIn("- h Luc #apubl od\n", text)

    def test_conjoint_inconnu_devenu_connu(self):
        mother = self.person("Julie", "NOIR", "F")
        self.link(self.ids["@I5@"], mother, "époux")
        self.link(mother, self.ids["@I7@"], "parent")
        text, _ = self.build()
        self.assertIn("fam PETIT Paul #apubl 1700 od + NOIR Julie #apubl od\nbeg\n- f Anne", text)

    def test_date_corrigee_par_un_acte(self):
        event = self.sql("INSERT INTO events(person_id, kind, date, place) "
                         "VALUES (?, 'naissance', '03 MAR 1781', 'Ville')", self.ids["@I4@"])
        self.proof(event, "A", "Registre de Ville")
        text, update = self.build()
        self.assertIn("#birt 3/3/1781 #p Ville #s Registre_de_Ville_-_https://exemple.org/1_(acte_lu)\n"
                      "note selon la famille\nnote Autre valeur relevée : 1780\n", text)
        self.assertIn("- f Rose #apriv 3/3/1781 #bp Ville", text)
        self.assertEqual(len(update.report["events_changed"]), 1)

    def test_valeur_refutee_ignoree(self):
        event = self.sql("INSERT INTO events(person_id, kind, date) VALUES (?, 'naissance', '1790')", self.ids["@I4@"])
        self.proof(event, "B", "Autre arbre", "[RÉFUTÉ PAR A n°1]")
        self.assertEqual(self.build()[0], GW)

    def test_mariage_et_deces_ajoutes(self):
        wife = self.person("Lucie", "BLANC", "F")
        self.link(self.ids["@I3@"], wife, "époux")
        for person in (self.ids["@I3@"], wife):
            self.sql("INSERT INTO events(person_id, kind, date) VALUES (?, 'mariage', '05 FEB 1800')", person)
        self.sql("UPDATE events SET date='1810' WHERE person_id=? AND kind='décès'", self.ids["@I3@"])
        text, _ = self.build()
        self.assertIn("fam DUPONT Jean.1 +5/2/1800 BLANC Lucie #apubl od\nfevt\n#marr 5/2/1800\nend fevt", text)
        self.assertIn("- h Jean.1 #apubl 1776 1810\n", text)
        self.assertIn("+4/7/1775 #mp Ville,_France #ms Arbre_X", text)

    def test_doublon_fusionne(self):
        old = self.ids["@I4@"]
        self.sql("DELETE FROM evidence WHERE event_id IN (SELECT id FROM events WHERE person_id=?)", old)
        self.sql("DELETE FROM evidence WHERE relation_id IN (SELECT id FROM relations WHERE person_b=?)", old)
        self.sql("DELETE FROM events WHERE person_id=?", old)
        self.sql("DELETE FROM relations WHERE person_b=?", old)
        self.sql("DELETE FROM persons WHERE id=?", old)
        text, update = self.build()
        self.assertNotIn("Rose", text)
        self.assertEqual(len(update.report["removed"]), 1)

    def test_personne_recente_privee(self):
        child = self.person("Zoé", "SEULE", "F")
        self.sql("INSERT INTO events(person_id, kind, date) VALUES (?, 'naissance', '1990')", child)
        text, _ = self.build()
        self.assertIn("SEULE Zoé #apriv 1990", text)

    def test_ligne_de_commande(self):
        out = self.dir / "maj.gw"
        self.assertEqual(self.run_main(gm, [str(self.db), str(self.gw), str(out)])[0], 0)
        self.assertEqual(out.read_bytes(), GW.encode())
        self.assertEqual(self.run_main(gm, [str(self.db), str(self.gw), str(self.gw)])[0], 2)
        self.ged.write_bytes(GED.replace("Rose", "Lise").encode())
        code, message = self.run_main(gm, [str(self.db), str(self.gw), str(self.dir / "non.gw")])
        self.assertEqual(code, 1)
        self.assertIn("même jour", message)
        self.assertFalse((self.dir / "non.gw").exists())

    def test_format_inconnu_refuse(self):
        self.gw.write_bytes((GW + "bloc inconnu\n").encode())
        with self.assertRaises(gm.FormatError):
            gm.build(self.db, self.gw, self.ged)


if __name__ == "__main__":
    unittest.main()
