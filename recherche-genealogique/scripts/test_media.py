#!/usr/bin/env python3
"""Tests for media.py and migrate_v0110_to_v0120.py (Phase 4)."""
import hashlib
import json
import sqlite3
import subprocess
import sys
import tempfile
from pathlib import Path

SCRIPTS = Path(__file__).parent
sys.path.insert(0, str(SCRIPTS))


def run_script(script, *args, lang="fr"):
    result = subprocess.run(
        [sys.executable, str(SCRIPTS / script), "--lang", lang, *args],
        capture_output=True, text=True,
    )
    return result.returncode, result.stdout, result.stderr


def create_test_db(path):
    schema = (SCRIPTS / "schema.sql").read_text(encoding="utf-8")
    conn = sqlite3.connect(path)
    conn.executescript(schema)
    conn.execute("INSERT INTO persons (full_name) VALUES ('Jean MARTIN')")
    conn.execute("INSERT INTO sources (label) VALUES ('AD69, décès 1936')")
    conn.execute("INSERT INTO events (person_id, kind, date) VALUES (1, 'décès', '1936')")
    conn.commit()
    conn.close()


def create_v0110_db(path):
    """Create a v0.11.0 database (without media tables)."""
    conn = sqlite3.connect(path)
    conn.executescript("""
        CREATE TABLE schema_version (version TEXT PRIMARY KEY, applied_at TEXT NOT NULL DEFAULT (datetime('now')));
        CREATE TABLE persons (id INTEGER PRIMARY KEY, gedcom_id TEXT, full_name TEXT NOT NULL,
          given_names TEXT, surname TEXT, birth_name TEXT, sex TEXT, notes TEXT);
        CREATE TABLE sources (id INTEGER PRIMARY KEY, label TEXT NOT NULL, url TEXT,
          reference TEXT, local_file TEXT, consulted TEXT);
        CREATE TABLE events (id INTEGER PRIMARY KEY, person_id INTEGER NOT NULL REFERENCES persons(id),
          kind TEXT NOT NULL, date TEXT, place TEXT, details TEXT,
          date_original TEXT, date_semantic TEXT, place_id INTEGER);
        CREATE TABLE relations (id INTEGER PRIMARY KEY, person_a INTEGER NOT NULL REFERENCES persons(id),
          person_b INTEGER NOT NULL REFERENCES persons(id), kind TEXT NOT NULL);
        CREATE TABLE evidence (id INTEGER PRIMARY KEY, claim TEXT NOT NULL,
          event_id INTEGER REFERENCES events(id), relation_id INTEGER REFERENCES relations(id),
          source_id INTEGER REFERENCES sources(id),
          certainty TEXT NOT NULL CHECK (certainty IN ('A','B','C')), reader TEXT, notes TEXT);
        CREATE TABLE research_log (id INTEGER PRIMARY KEY, searched_on TEXT, base TEXT NOT NULL,
          query TEXT NOT NULL, period TEXT, result TEXT NOT NULL, next_step TEXT,
          question_id INTEGER, operator TEXT, repository TEXT, scope TEXT, query_literal TEXT,
          spellings TEXT, filters TEXT, page_range TEXT, method TEXT, outcome TEXT,
          cost TEXT, resume_instructions TEXT);
        CREATE TABLE help_requests (id INTEGER PRIMARY KEY, asked_on TEXT, request TEXT NOT NULL,
          answer TEXT, status TEXT DEFAULT 'ouverte');
        CREATE TABLE parametres (cle TEXT PRIMARY KEY, valeur TEXT NOT NULL);
        CREATE TABLE readings (id INTEGER PRIMARY KEY, source_id INTEGER NOT NULL REFERENCES sources(id),
          locator_type TEXT, locator_value TEXT, region TEXT, transcription TEXT, translation TEXT,
          observation TEXT, reader TEXT, read_at TEXT DEFAULT (datetime('now')),
          supersedes INTEGER REFERENCES readings(id));
        CREATE TABLE claims (id INTEGER PRIMARY KEY,
          subject_type TEXT NOT NULL CHECK (subject_type IN ('person','event','relation')),
          subject_id INTEGER NOT NULL, proposition TEXT NOT NULL,
          status TEXT NOT NULL DEFAULT 'proposed'
                  CHECK (status IN ('proposed','supported','disputed','rejected')),
          certainty TEXT CHECK (certainty IN ('A','B','C')),
          created_by TEXT, created_at TEXT DEFAULT (datetime('now')),
          supersedes INTEGER REFERENCES claims(id), notes TEXT);
        CREATE TABLE claim_readings (id INTEGER PRIMARY KEY,
          claim_id INTEGER NOT NULL REFERENCES claims(id),
          reading_id INTEGER NOT NULL REFERENCES readings(id),
          stance TEXT NOT NULL DEFAULT 'supports'
                  CHECK (stance IN ('supports','contradicts','neutral')),
          note TEXT, UNIQUE (claim_id, reading_id));
        CREATE TABLE questions (id INTEGER PRIMARY KEY, subject_person_id INTEGER REFERENCES persons(id),
          question TEXT NOT NULL, priority TEXT NOT NULL DEFAULT 'normal'
                  CHECK (priority IN ('low','normal','high')),
          state TEXT NOT NULL DEFAULT 'open'
                  CHECK (state IN ('open','in_progress','blocked','closed')),
          next_step TEXT, opened_at TEXT DEFAULT (datetime('now')), closed_at TEXT,
          closing_decision TEXT, created_by TEXT);
        CREATE TABLE tasks (id INTEGER PRIMARY KEY, question_id INTEGER REFERENCES questions(id),
          description TEXT NOT NULL, assignee TEXT, due_date TEXT, blocked_by TEXT,
          status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','done','abandoned')),
          result TEXT, created_at TEXT DEFAULT (datetime('now')), completed_at TEXT);
        CREATE TABLE places (id INTEGER PRIMARY KEY, name TEXT NOT NULL, historical_names TEXT,
          latitude REAL, longitude REAL, precision TEXT,
          parent_place_id INTEGER REFERENCES places(id), notes TEXT);
        INSERT INTO schema_version (version) VALUES ('0.11.0');
    """)
    conn.execute("INSERT INTO persons (full_name) VALUES ('Jean MARTIN')")
    conn.commit()
    conn.close()


def test_schema_has_phase4():
    schema = (SCRIPTS / "schema.sql").read_text(encoding="utf-8")
    assert "CREATE TABLE IF NOT EXISTS media" in schema
    assert "CREATE TABLE IF NOT EXISTS media_people" in schema
    assert "CREATE TABLE IF NOT EXISTS media_events" in schema
    assert "sha256" in schema
    assert "derived_from_media_id" in schema
    print("  OK schema has Phase 4")


def test_init_creates_phase4():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        rc, out, err = run_script("init_db.py", db_path)
        assert rc == 0
        conn = sqlite3.connect(db_path)
        tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        conn.close()
        assert "media" in tables
        assert "media_people" in tables
        assert "media_events" in tables
        print("  OK init creates Phase 4")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_media_ajouter():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        rc, out, err = run_script("media.py", db_path, "ajouter",
                                   "--fichier", "sources/acte.jpg", "--source", "1")
        assert rc == 0, f"ajouter failed: {err}"
        conn = sqlite3.connect(db_path)
        row = conn.execute("SELECT * FROM media").fetchone()
        conn.close()
        assert row is not None
        assert row[2] == "sources/acte.jpg"
        print("  OK media ajouter")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_media_derivative():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        run_script("media.py", db_path, "ajouter", "--fichier", "original.jpg", "--source", "1")
        rc, out, err = run_script("media.py", db_path, "ajouter",
                                   "--fichier", "crop.jpg", "--parent", "1",
                                   "--page", "17", "--zone", "10,50,480,96")
        assert rc == 0, f"derivative failed: {err}"
        conn = sqlite3.connect(db_path)
        row = conn.execute(
            "SELECT media_type, derived_from_media_id, derived_page, derived_region "
            "FROM media WHERE filename='crop.jpg'"
        ).fetchone()
        conn.close()
        assert row[0] == "derivative"
        assert row[1] == 1
        assert row[2] == 17
        assert row[3] == "10,50,480,96"
        print("  OK media derivative")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_media_lier_personne():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        run_script("media.py", db_path, "ajouter", "--fichier", "photo.jpg")
        rc, out, err = run_script("media.py", db_path, "lier", "1",
                                   "--personne", "1", "--role", "portrait")
        assert rc == 0, f"lier failed: {err}"
        conn = sqlite3.connect(db_path)
        row = conn.execute("SELECT * FROM media_people").fetchone()
        conn.close()
        assert row is not None
        assert row[2] == "portrait"
        print("  OK media lier personne")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_media_lier_event():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        run_script("media.py", db_path, "ajouter", "--fichier", "acte.jpg")
        rc, out, err = run_script("media.py", db_path, "lier-event", "1", "--evenement", "1")
        assert rc == 0, f"lier-event failed: {err}"
        conn = sqlite3.connect(db_path)
        row = conn.execute("SELECT * FROM media_events").fetchone()
        conn.close()
        assert row is not None
        print("  OK media lier event")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_media_sceller_verifier():
    with tempfile.TemporaryDirectory() as tmpdir:
        db_path = str(Path(tmpdir) / "test.db")
        # Create a real file to seal
        test_file = Path(tmpdir) / "test_image.jpg"
        test_file.write_bytes(b"fake image data for testing")
        expected_hash = hashlib.sha256(b"fake image data for testing").hexdigest()

        try:
            create_test_db(db_path)
            run_script("media.py", db_path, "ajouter", "--fichier", str(test_file))
            # Seal it
            rc, out, err = run_script("media.py", db_path, "sceller", "--racine", tmpdir)
            assert rc == 0, f"sceller failed: {err}"
            conn = sqlite3.connect(db_path)
            row = conn.execute("SELECT sha256 FROM media").fetchone()
            conn.close()
            assert row[0] == expected_hash, f"hash mismatch: {row[0]} vs {expected_hash}"
            # Verify it
            rc, out, err = run_script("media.py", db_path, "verifier", "--racine", tmpdir)
            assert rc == 0, f"verifier failed: {err}"
            print("  OK media sceller + verifier")
        finally:
            Path(db_path).unlink(missing_ok=True)


def test_media_verifier_detects_change():
    with tempfile.TemporaryDirectory() as tmpdir:
        db_path = str(Path(tmpdir) / "test.db")
        test_file = Path(tmpdir) / "test_image.jpg"
        test_file.write_bytes(b"original data")

        try:
            create_test_db(db_path)
            run_script("media.py", db_path, "ajouter", "--fichier", str(test_file))
            run_script("media.py", db_path, "sceller", "--racine", tmpdir)
            # Modify the file
            test_file.write_bytes(b"modified data")
            # Verify should detect the change
            rc, out, err = run_script("media.py", db_path, "verifier", "--racine", tmpdir)
            assert rc == 1, "verifier should return 1 for changed file"
            print("  OK media verifier detects change")
        finally:
            Path(db_path).unlink(missing_ok=True)


def test_media_liste():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        run_script("media.py", db_path, "ajouter", "--fichier", "a.jpg")
        run_script("media.py", db_path, "ajouter", "--fichier", "b.jpg")
        rc, out, err = run_script("media.py", db_path, "liste")
        assert rc == 0
        assert "a.jpg" in out
        assert "b.jpg" in out
        print("  OK media liste")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_media_detail():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        run_script("media.py", db_path, "ajouter", "--fichier", "photo.jpg", "--source", "1")
        run_script("media.py", db_path, "lier", "1", "--personne", "1", "--role", "portrait")
        rc, out, err = run_script("media.py", db_path, "detail", "1")
        assert rc == 0
        assert "photo.jpg" in out
        assert "MARTIN" in out
        print("  OK media detail")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_media_derives():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        run_script("media.py", db_path, "ajouter", "--fichier", "original.jpg")
        run_script("media.py", db_path, "ajouter", "--fichier", "crop1.jpg", "--parent", "1")
        run_script("media.py", db_path, "ajouter", "--fichier", "crop2.jpg", "--parent", "1")
        rc, out, err = run_script("media.py", db_path, "derives", "1")
        assert rc == 0
        assert "crop1.jpg" in out
        assert "crop2.jpg" in out
        print("  OK media derives")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_migrate4_dry_run():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_v0110_db(db_path)
        rc, out, err = run_script("migrate_v0110_to_v0120.py", db_path, "--essai")
        assert rc == 0, f"migrate4 dry run failed: {err}"
        conn = sqlite3.connect(db_path)
        tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        conn.close()
        assert "media" not in tables
        print("  OK migrate4 dry run")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_migrate4_creates():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_v0110_db(db_path)
        rc, out, err = run_script("migrate_v0110_to_v0120.py", db_path)
        assert rc == 0, f"migrate4 failed: {err}"
        conn = sqlite3.connect(db_path)
        tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        conn.close()
        assert "media" in tables
        assert "media_people" in tables
        assert "media_events" in tables
        print("  OK migrate4 creates")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_genealogie_media_command():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        rc, out, err = run_script("genealogie.py", "media", db_path, "liste")
        assert rc == 0, f"genealogie media failed: {err}"
        print("  OK genealogie media command")
    finally:
        Path(db_path).unlink(missing_ok=True)


def main():
    print("Tests Phase 4 — média dérivés et SHA-256")
    print("=" * 50)
    tests = [
        test_schema_has_phase4, test_init_creates_phase4,
        test_media_ajouter, test_media_derivative,
        test_media_lier_personne, test_media_lier_event,
        test_media_sceller_verifier, test_media_verifier_detects_change,
        test_media_liste, test_media_detail, test_media_derives,
        test_migrate4_dry_run, test_migrate4_creates,
        test_genealogie_media_command,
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
