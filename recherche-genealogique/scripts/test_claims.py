#!/usr/bin/env python3
"""Tests for claims.py and migrate_v084_to_v090.py (Phase 1)."""
import json
import sqlite3
import subprocess
import sys
import tempfile
from pathlib import Path

SCRIPTS = Path(__file__).parent
sys.path.insert(0, str(SCRIPTS))


def run_script(script, *args, lang="fr"):
    """Run a script and return (returncode, stdout, stderr)."""
    result = subprocess.run(
        [sys.executable, str(SCRIPTS / script), "--lang", lang, *args],
        capture_output=True, text=True,
    )
    return result.returncode, result.stdout, result.stderr


def create_test_db(path):
    """Create a minimal test database with the v0.9.0 schema."""
    schema = (SCRIPTS / "schema.sql").read_text(encoding="utf-8")
    conn = sqlite3.connect(path)
    conn.executescript(schema)
    # Add test data
    conn.execute("INSERT INTO persons (full_name, given_names, surname) VALUES ('Jean MARTIN', 'Jean', 'MARTIN')")
    conn.execute("INSERT INTO sources (label, reference) VALUES ('AD69, décès 1936', 'cote 42, vue 17')")
    conn.execute("INSERT INTO events (person_id, kind, date, place) VALUES (1, 'décès', '1936-05-08', 'Lyon')")
    conn.execute("INSERT INTO relations (person_a, person_b, kind) VALUES (1, 1, 'époux')")
    conn.commit()
    conn.close()


def create_old_db(path):
    """Create a v0.8.x database (without claims/readings tables)."""
    conn = sqlite3.connect(path)
    conn.executescript("""
        CREATE TABLE persons (
          id INTEGER PRIMARY KEY, gedcom_id TEXT, full_name TEXT NOT NULL,
          given_names TEXT, surname TEXT, birth_name TEXT, sex TEXT, notes TEXT
        );
        CREATE TABLE sources (
          id INTEGER PRIMARY KEY, label TEXT NOT NULL, url TEXT,
          reference TEXT, local_file TEXT, consulted TEXT
        );
        CREATE TABLE events (
          id INTEGER PRIMARY KEY, person_id INTEGER NOT NULL REFERENCES persons(id),
          kind TEXT NOT NULL, date TEXT, place TEXT, details TEXT
        );
        CREATE TABLE relations (
          id INTEGER PRIMARY KEY, person_a INTEGER NOT NULL REFERENCES persons(id),
          person_b INTEGER NOT NULL REFERENCES persons(id), kind TEXT NOT NULL
        );
        CREATE TABLE evidence (
          id INTEGER PRIMARY KEY, claim TEXT NOT NULL,
          event_id INTEGER REFERENCES events(id), relation_id INTEGER REFERENCES relations(id),
          source_id INTEGER REFERENCES sources(id),
          certainty TEXT NOT NULL CHECK (certainty IN ('A','B','C')),
          reader TEXT, notes TEXT
        );
        CREATE TABLE research_log (
          id INTEGER PRIMARY KEY, searched_on TEXT, base TEXT NOT NULL,
          query TEXT NOT NULL, period TEXT, result TEXT NOT NULL, next_step TEXT
        );
        CREATE TABLE help_requests (
          id INTEGER PRIMARY KEY, asked_on TEXT, request TEXT NOT NULL,
          answer TEXT, status TEXT DEFAULT 'ouverte'
        );
        CREATE TABLE parametres (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL);
    """)
    # Add test data with evidence
    conn.execute("INSERT INTO persons (full_name) VALUES ('Jean MARTIN')")
    conn.execute("INSERT INTO sources (label) VALUES ('AD69, décès 1936')")
    conn.execute("INSERT INTO events (person_id, kind, date) VALUES (1, 'décès', '1936-05-08')")
    conn.execute("INSERT INTO evidence (claim, event_id, source_id, certainty, reader, notes) "
                 "VALUES ('Jean MARTIN : décès 1936-05-08 Lyon', 1, 1, 'A', 'assistant IA', '« Décédé le 8 mai 1936 »')")
    conn.execute("INSERT INTO evidence (claim, event_id, source_id, certainty, reader, notes) "
                 "VALUES ('Jean MARTIN : décès 1936 Lyon', 1, 1, 'B', 'assistant IA', 'notice Geneanet')")
    conn.commit()
    conn.close()


def test_schema_has_new_tables():
    """Schema.sql contains the new Phase 1 tables."""
    schema = (SCRIPTS / "schema.sql").read_text(encoding="utf-8")
    assert "CREATE TABLE IF NOT EXISTS readings" in schema
    assert "CREATE TABLE IF NOT EXISTS claims" in schema
    assert "CREATE TABLE IF NOT EXISTS claim_readings" in schema
    assert "CREATE TABLE IF NOT EXISTS schema_version" in schema
    print("  OK schema has new tables")


def test_init_creates_new_tables():
    """init_db.py creates the new tables."""
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        rc, out, err = run_script("init_db.py", db_path)
        assert rc == 0, f"init failed: {err}"
        conn = sqlite3.connect(db_path)
        tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        conn.close()
        assert "readings" in tables, "readings table missing"
        assert "claims" in tables, "claims table missing"
        assert "claim_readings" in tables, "claim_readings table missing"
        assert "schema_version" in tables, "schema_version table missing"
        print("  OK init creates new tables")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_claims_lire():
    """claims.py lire records a reading."""
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        rc, out, err = run_script("claims.py", db_path, "lire", "1",
                                   "--scan", "17",
                                   "--transcription", "Décédé le 8 mai 1936 à Lyon",
                                   "--lecteur", "Marie")
        assert rc == 0, f"lire failed: {err}"
        assert "Lecture" in out or "reading" in out.lower()
        conn = sqlite3.connect(db_path)
        row = conn.execute("SELECT * FROM readings WHERE source_id=1").fetchone()
        conn.close()
        assert row is not None, "reading not found in DB"
        assert row[2] == "scan", f"locator_type: {row[2]}"
        assert row[3] == "17", f"locator_value: {row[3]}"
        print("  OK claims lire")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_claims_claim():
    """claims.py claim creates a claim."""
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        rc, out, err = run_script("claims.py", db_path, "claim",
                                   "--sujet", "event:1",
                                   "--proposition", "Décès à Lyon le 08-05-1936",
                                   "--niveau", "A",
                                   "--statut", "supported")
        assert rc == 0, f"claim failed: {err}"
        conn = sqlite3.connect(db_path)
        row = conn.execute("SELECT * FROM claims WHERE subject_type='event' AND subject_id=1").fetchone()
        conn.close()
        assert row is not None, "claim not found"
        assert row[3] == "Décès à Lyon le 08-05-1936", f"proposition: {row[3]}"
        assert row[5] == "A", f"certainty: {row[5]}"
        print("  OK claims claim")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_claims_lier():
    """claims.py lier links a reading to a claim."""
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        # Create reading
        run_script("claims.py", db_path, "lire", "1", "--transcription", "Test lecture")
        # Create claim
        run_script("claims.py", db_path, "claim", "--sujet", "event:1",
                    "--proposition", "Test proposition", "--niveau", "A")
        # Link them
        rc, out, err = run_script("claims.py", db_path, "lier", "1", "1", "--position", "supports")
        assert rc == 0, f"lier failed: {err}"
        conn = sqlite3.connect(db_path)
        row = conn.execute("SELECT * FROM claim_readings WHERE claim_id=1 AND reading_id=1").fetchone()
        conn.close()
        assert row is not None, "link not found"
        assert row[3] == "supports", f"stance: {row[3]}"
        print("  OK claims lier")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_claims_lier_contradicts():
    """claims.py lier with contradicts stance."""
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        run_script("claims.py", db_path, "lire", "1", "--transcription", "Date: 1936")
        run_script("claims.py", db_path, "lire", "1", "--transcription", "Date: 1937")
        run_script("claims.py", db_path, "claim", "--sujet", "event:1",
                    "--proposition", "Décès en 1936", "--niveau", "A", "--statut", "disputed")
        run_script("claims.py", db_path, "lier", "1", "1", "--position", "supports")
        rc, out, err = run_script("claims.py", db_path, "lier", "1", "2", "--position", "contradicts")
        assert rc == 0, f"lier contradicts failed: {err}"
        # Check contredits command
        rc, out, err = run_script("claims.py", db_path, "contredits")
        assert rc == 0
        assert "1936" in out or "contradiction" in out.lower()
        print("  OK claims lier contradicts + contredits")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_claims_liste():
    """claims.py liste lists claims."""
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        run_script("claims.py", db_path, "claim", "--sujet", "event:1",
                    "--proposition", "Test 1", "--niveau", "A")
        run_script("claims.py", db_path, "claim", "--sujet", "event:1",
                    "--proposition", "Test 2", "--niveau", "B", "--statut", "disputed")
        rc, out, err = run_script("claims.py", db_path, "liste")
        assert rc == 0
        assert "Test 1" in out
        assert "Test 2" in out
        # Filter by status
        rc, out, err = run_script("claims.py", db_path, "liste", "--statut", "disputed")
        assert rc == 0
        assert "Test 2" in out
        assert "Test 1" not in out
        print("  OK claims liste")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_claims_detail():
    """claims.py detail shows claim with readings."""
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        run_script("claims.py", db_path, "lire", "1", "--scan", "17",
                    "--transcription", "Décédé le 8 mai 1936")
        run_script("claims.py", db_path, "claim", "--sujet", "event:1",
                    "--proposition", "Décès le 08-05-1936", "--niveau", "A")
        run_script("claims.py", db_path, "lier", "1", "1")
        rc, out, err = run_script("claims.py", db_path, "detail", "1")
        assert rc == 0
        assert "Décès le 08-05-1936" in out
        assert "scan 17" in out or "17" in out
        print("  OK claims detail")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_migrate_dry_run():
    """Migration dry run does not write."""
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_old_db(db_path)
        rc, out, err = run_script("migrate_v084_to_v090.py", db_path, "--essai")
        assert rc == 0, f"migrate dry run failed: {err}"
        # Verify nothing was written
        conn = sqlite3.connect(db_path)
        tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        conn.close()
        assert "claims" not in tables, "claims table should not exist after dry run"
        print("  OK migrate dry run")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_migrate_converts_evidence():
    """Migration converts evidence rows to claims + readings."""
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_old_db(db_path)
        rc, out, err = run_script("migrate_v084_to_v090.py", db_path)
        assert rc == 0, f"migrate failed: {err}"
        conn = sqlite3.connect(db_path)
        # Check tables exist
        tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        assert "claims" in tables
        assert "readings" in tables
        assert "claim_readings" in tables
        # Check data was converted
        claims = conn.execute("SELECT COUNT(*) FROM claims").fetchone()[0]
        readings = conn.execute("SELECT COUNT(*) FROM readings").fetchone()[0]
        links = conn.execute("SELECT COUNT(*) FROM claim_readings").fetchone()[0]
        conn.close()
        assert claims == 2, f"expected 2 claims, got {claims}"
        assert readings == 2, f"expected 2 readings, got {readings}"
        assert links == 2, f"expected 2 links, got {links}"
        print("  OK migrate converts evidence")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_migrate_preserves_evidence():
    """Migration keeps the original evidence table intact."""
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_old_db(db_path)
        run_script("migrate_v084_to_v090.py", db_path)
        conn = sqlite3.connect(db_path)
        count = conn.execute("SELECT COUNT(*) FROM evidence").fetchone()[0]
        conn.close()
        assert count == 2, f"evidence table should still have 2 rows, got {count}"
        print("  OK migrate preserves evidence")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_genealogie_claims_command():
    """genealogie.py routes the claims command."""
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        rc, out, err = run_script("genealogie.py", "claims", db_path, "liste")
        assert rc == 0, f"genealogie claims failed: {err}"
        print("  OK genealogie claims command")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_genealogie_migrer_command():
    """genealogie.py routes the migrer command."""
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_old_db(db_path)
        rc, out, err = run_script("genealogie.py", "migrer", db_path, "--essai")
        assert rc == 0, f"genealogie migrer failed: {err}"
        print("  OK genealogie migrer command")
    finally:
        Path(db_path).unlink(missing_ok=True)


def main():
    print("Tests Phase 1 — claims et readings")
    print("=" * 50)
    tests = [
        test_schema_has_new_tables,
        test_init_creates_new_tables,
        test_claims_lire,
        test_claims_claim,
        test_claims_lier,
        test_claims_lier_contradicts,
        test_claims_liste,
        test_claims_detail,
        test_migrate_dry_run,
        test_migrate_converts_evidence,
        test_migrate_preserves_evidence,
        test_genealogie_claims_command,
        test_genealogie_migrer_command,
    ]
    failed = 0
    for test in tests:
        try:
            test()
        except AssertionError as e:
            print(f"  FAIL {test.__name__}: {e}")
            failed += 1
        except Exception as e:
            print(f"  ERROR {test.__name__}: {e}")
            failed += 1
    print("=" * 50)
    if failed:
        print(f"{failed} test(s) failed")
        return 1
    print(f"All {len(tests)} tests passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
