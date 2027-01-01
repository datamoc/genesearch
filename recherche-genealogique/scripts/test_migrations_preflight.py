"""Regression tests for ordered migration preflight and duplicate-run refusal."""
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).parent
sys.path.insert(0, str(SCRIPTS))

from test_claims import create_old_db  # noqa: E402

MIGRATIONS = (
    "migrate_v084_to_v090.py",
    "migrate_v090_to_v0100.py",
    "migrate_v0100_to_v0110.py",
    "migrate_v0110_to_v0120.py",
    "migrate_v0120_to_v0130.py",
    "migrate_v0130_to_v0140.py",
    "migrate_v0140_to_v0150.py",
)


def run_script(script, db_path):
    return subprocess.run(
        [sys.executable, str(SCRIPTS / script), "--lang", "fr", str(db_path)],
        capture_output=True, text=True, timeout=60,
    )


class MigrationPreflightTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.db = Path(self.temporary.name) / "migration.db"

    def counts(self):
        conn = sqlite3.connect(str(self.db))
        try:
            return {
                table: conn.execute(f"SELECT COUNT(*) FROM {table}").fetchone()[0]
                for table in ("evidence", "readings", "claims", "claim_readings")
            }
        finally:
            conn.close()

    def test_full_chain_succeeds_and_reruns_are_refused(self):
        create_old_db(self.db)
        for script in MIGRATIONS:
            with self.subTest(script=script):
                result = run_script(script, self.db)
                self.assertEqual(result.returncode, 0, result.stderr)

        conn = sqlite3.connect(str(self.db))
        try:
            versions = {
                row[0] for row in conn.execute("SELECT version FROM schema_version")
            }
            self.assertEqual(versions, {
                "0.9.0", "0.10.0", "0.11.0", "0.12.0", "0.13.0", "0.14.0", "0.15.0"
            })
            self.assertEqual(conn.execute("PRAGMA integrity_check").fetchone()[0], "ok")
            self.assertEqual(conn.execute("PRAGMA foreign_key_check").fetchall(), [])
        finally:
            conn.close()
        before = self.counts()
        self.assertEqual(before, {
            "evidence": 2, "readings": 2, "claims": 2, "claim_readings": 2
        })

        for script in MIGRATIONS[:-2]:
            with self.subTest(rerun=script):
                result = run_script(script, self.db)
                self.assertEqual(result.returncode, 1, result.stdout)
                self.assertEqual(self.counts(), before)
        # The last two report « already done » instead of refusing.
        for script in MIGRATIONS[-2:]:
            with self.subTest(rerun=script):
                result = run_script(script, self.db)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(self.counts(), before)

        conn = sqlite3.connect(str(self.db))
        conn.execute("INSERT INTO schema_version(version) VALUES ('0.99.0')")
        conn.commit()
        conn.close()
        conn = sqlite3.connect(str(self.db))
        conn.execute("DELETE FROM schema_version WHERE version = '0.15.0'")
        conn.commit()
        conn.close()
        unknown = run_script(MIGRATIONS[-1], self.db)
        self.assertEqual(unknown.returncode, 1, unknown.stdout)
        self.assertEqual(self.counts(), before)

    def test_legacy_rerun_is_refused_even_without_version_table(self):
        create_old_db(self.db)
        first = run_script(MIGRATIONS[0], self.db)
        self.assertEqual(first.returncode, 0, first.stderr)
        before = self.counts()
        conn = sqlite3.connect(str(self.db))
        conn.execute("DROP TABLE schema_version")
        conn.commit()
        conn.close()

        second = run_script(MIGRATIONS[0], self.db)
        self.assertEqual(second.returncode, 1, second.stdout)
        self.assertEqual(self.counts(), before)

    def test_wrong_or_inconsistent_source_is_refused_before_writes(self):
        create_old_db(self.db)
        conn = sqlite3.connect(str(self.db))
        conn.execute("""CREATE TABLE schema_version (
          version TEXT PRIMARY KEY,
          applied_at TEXT NOT NULL DEFAULT (datetime('now'))
        )""")
        conn.execute("INSERT INTO schema_version(version) VALUES ('0.9.0')")
        conn.commit()
        conn.close()

        legacy = run_script(MIGRATIONS[0], self.db)
        self.assertEqual(legacy.returncode, 1, legacy.stdout)
        wrong_source = run_script(MIGRATIONS[2], self.db)
        self.assertEqual(wrong_source.returncode, 1, wrong_source.stdout)
        conn = sqlite3.connect(str(self.db))
        try:
            objects = {
                row[0] for row in conn.execute(
                    "SELECT name FROM sqlite_master WHERE type = 'table'"
                )
            }
            self.assertNotIn("readings", objects)
            self.assertNotIn("places", objects)
            self.assertEqual(conn.execute("SELECT COUNT(*) FROM evidence").fetchone()[0], 2)
        finally:
            conn.close()


if __name__ == "__main__":
    unittest.main(verbosity=2)
