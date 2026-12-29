#!/usr/bin/env python3
"""Tests synthétiques du classeur de parenté, sans données familiales réelles."""
import json
import os
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "classer_alertes_ascendance.py"


class ClasserAlertesAscendanceTest(unittest.TestCase):
    def test_direct_conjoint_descendance_partiel_hors_et_events(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory) / "test.db"
            connection = sqlite3.connect(base)
            connection.executescript("""
                CREATE TABLE persons (id INTEGER PRIMARY KEY, full_name TEXT);
                CREATE TABLE relations (id INTEGER PRIMARY KEY, person_a INTEGER, person_b INTEGER, kind TEXT);
                CREATE TABLE events (id INTEGER PRIMARY KEY, person_id INTEGER, kind TEXT);
                INSERT INTO persons VALUES
                    (1, 'Root'), (2, 'Parent A'), (3, 'Parent B'), (4, 'Spouse'),
                    (5, 'Spouse parent'), (6, 'Child'), (7, 'Outside A'), (8, 'Outside B');
                INSERT INTO relations VALUES
                    (10, 2, 1, 'parent'), (11, 3, 1, 'parent'),
                    (12, 1, 4, 'époux'), (13, 5, 4, 'parent'),
                    (14, 1, 6, 'parent'), (15, 4, 6, 'parent'),
                    (16, 7, 8, 'parent');
                INSERT INTO events VALUES
                    (100, 6, 'naissance'), (101, 5, 'naissance'), (102, 8, 'naissance');
            """)
            connection.commit()
            connection.close()
            issues = [
                {"type": "relation_sans_preuve", "id": 10},
                {"type": "relation_sans_preuve", "id": 13},
                {"type": "relation_sans_preuve", "id": 14},
                {"type": "relation_sans_preuve", "id": 16},
                {"type": "A_sans_transcription", "id": 900, "event_id": 100},
                {"type": "date_B_divergente", "id": 901, "event_id": 101},
                {"type": "A_sans_transcription", "id": 902, "event_id": 102},
                {"type": "relation_sans_preuve", "id": 999},
            ]
            report = Path(directory) / "report.json"
            report.write_text(json.dumps({"comparison": {"added_issues": issues}, "issues": issues}), encoding="utf-8")
            output = Path(directory) / "out.json"
            environment = dict(os.environ, PYTHONIOENCODING="utf-8")
            completed = subprocess.run(
                [sys.executable, str(SCRIPT), str(base), "Root", str(report), str(output), "--ajouts"],
                cwd=ROOT, env=environment, text=True, capture_output=True, check=True,
            )
            console = json.loads(completed.stdout)
            result = json.loads(output.read_text(encoding="utf-8"))

            self.assertEqual(console["direct_ancestor_count_including_root"], 3)
            self.assertEqual(console["direct_descendant_count_including_root"], 2)
            self.assertEqual(console["spouses"][0]["ancestor_count_including_spouse"], 2)
            self.assertEqual(result["classification_counts"], {
                "direct": 1,
                "ascendance_conjoint": 2,
                "descendance_directe": 1,
                "partiel": 1,
                "hors_perimetre": 2,
                "relation_introuvable": 1,
            })
            classifications = {item["issue_key"]: item["classification"] for item in result["classified_issues"]}
            self.assertEqual(classifications, {
                "relation_sans_preuve:10": "direct",
                "relation_sans_preuve:13": "ascendance_conjoint",
                "relation_sans_preuve:14": "partiel",
                "relation_sans_preuve:16": "hors_perimetre",
                "A_sans_transcription:900": "descendance_directe",
                "date_B_divergente:901": "ascendance_conjoint",
                "A_sans_transcription:902": "hors_perimetre",
                "relation_sans_preuve:999": "relation_introuvable",
            })


if __name__ == "__main__":
    unittest.main()
