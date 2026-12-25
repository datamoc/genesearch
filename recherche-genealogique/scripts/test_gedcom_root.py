#!/usr/bin/env python3
"""Round-trip tests for the custom _ROOT tag (root person, sosa 1).

Export --complet marks the root person from the parametres table with
`1 _ROOT Y`; gedcom_import.py reads it back and restores the parametres row.
Synthetic temporary databases only; never touches the production arbre.db.
"""
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPTS))
import gedcom_export as ge  # noqa: E402

SCHEMA = (SCRIPTS / "schema.sql").read_text(encoding="utf-8")


def build_source_db(path: Path, racine: int | None) -> None:
    conn = sqlite3.connect(path)
    conn.executescript(SCHEMA)
    conn.executemany(
        "INSERT INTO persons (id, full_name, given_names, surname, sex) VALUES (?,?,?,?,?)",
        [(1, "Alfred FICTIF", "Alfred", "Fictif", "M"),
         (2, "Firmin FICTIF", "Firmin", "Fictif", "M"),
         (3, "Delia FICTIF", "Delia", "Fictif", "F")])
    conn.execute("INSERT INTO events (person_id, kind, date) VALUES (1,'naissance','1850')")
    conn.execute("INSERT INTO events (person_id, kind, date) VALUES (3,'naissance','2001')")
    conn.execute("INSERT INTO relations (person_a, person_b, kind) VALUES (1,3,'parent')")
    if racine is not None:
        conn.execute("INSERT INTO parametres (cle, valeur) VALUES ('racine_person_id', ?)",
                     (str(racine),))
    conn.commit()
    conn.close()


def block(ged: str, xref: str) -> str:
    lines, capture, out = ged.splitlines(), False, []
    for line in lines:
        if line.startswith("0 "):
            capture = line.startswith(f"0 {xref}")
        if capture:
            out.append(line)
    return "\n".join(out)


class RootRoundTripTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def export(self, db: Path, name: str, mask: bool) -> str:
        out = self.dir / name
        conn = sqlite3.connect(db)
        conn.row_factory = sqlite3.Row
        try:
            ge.export_complet(conn, db, out, mask=mask, journal=False)
        finally:
            conn.close()
        return out.read_text(encoding="utf-8")

    def test_export_marque_la_racine(self):
        db = self.dir / "source.db"
        build_source_db(db, racine=1)
        ged = self.export(db, "out.ged", mask=False)
        self.assertEqual(ged.count("1 _ROOT Y"), 1)
        self.assertIn("1 _ROOT Y", block(ged, "@I1@"))
        self.assertNotIn("_ROOT", block(ged, "@I2@"))

    def test_export_sans_parametres_ne_marque_rien(self):
        db = self.dir / "source.db"
        build_source_db(db, racine=None)
        # table parametres présente mais vide
        ged = self.export(db, "out.ged", mask=False)
        self.assertNotIn("_ROOT", ged)
        # table absente du tout (base ancienne)
        conn = sqlite3.connect(db)
        conn.execute("DROP TABLE parametres")
        conn.commit()
        conn.close()
        ged = self.export(db, "out2.ged", mask=False)
        self.assertNotIn("_ROOT", ged)

    def test_racine_masquee_conserve_le_tag(self):
        db = self.dir / "source.db"
        build_source_db(db, racine=3)  # Delia, née 2001 -> probablement vivante
        ged = self.export(db, "out.ged", mask=True)
        b3 = block(ged, "@I3@")
        self.assertIn("1 _ROOT Y", b3)
        self.assertIn(ge.tr("exp.masked.name"), b3)
        self.assertNotIn("Delia", b3)

    def test_aller_retour_export_puis_import(self):
        db1 = self.dir / "source.db"
        build_source_db(db1, racine=1)
        ged = self.export(db1, "out.ged", mask=False)

        db2 = self.dir / "cible.db"
        conn = sqlite3.connect(db2)
        conn.executescript(SCHEMA)
        conn.commit()
        conn.close()

        resultat = subprocess.run(
            [sys.executable, str(SCRIPTS / "gedcom_import.py"), str(self.dir / "out.ged"), str(db2)],
            capture_output=True, text=True)
        self.assertEqual(resultat.returncode, 0, resultat.stderr)

        conn = sqlite3.connect(db2)
        pid = conn.execute("SELECT id FROM persons WHERE full_name='Alfred FICTIF'").fetchone()[0]
        valeur = conn.execute(
            "SELECT valeur FROM parametres WHERE cle='racine_person_id'").fetchone()
        conn.close()
        self.assertIsNotNone(valeur)
        self.assertEqual(valeur[0], str(pid))


if __name__ == "__main__":
    unittest.main()
