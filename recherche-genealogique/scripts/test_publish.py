#!/usr/bin/env python3
"""Tests for publish.py and migrate_v0120_to_v0130.py (Phase 5)."""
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
    # Deceased person (born 1900, died 1980)
    conn.execute("INSERT INTO persons (full_name, published) VALUES ('Jean MARTIN', 0)")
    conn.execute("INSERT INTO events (person_id, kind, date, published) VALUES (1, 'naissance', '1900-01-15', 0)")
    conn.execute("INSERT INTO events (person_id, kind, date, published) VALUES (1, 'décès', '1980-06-20', 0)")
    # Living person (born 1990, no death)
    conn.execute("INSERT INTO persons (full_name, published) VALUES ('Marie DUPONT', 0)")
    conn.execute("INSERT INTO events (person_id, kind, date, published) VALUES (2, 'naissance', '1990-03-25', 0)")
    conn.commit()
    conn.close()


def create_v0120_db(path):
    """Create a v0.12.0 database (without published columns)."""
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
        CREATE TABLE media (id INTEGER PRIMARY KEY, source_id INTEGER REFERENCES sources(id),
          filename TEXT NOT NULL, original_filename TEXT, sha256 TEXT,
          media_type TEXT NOT NULL DEFAULT 'original'
                  CHECK (media_type IN ('original','derivative','transcription')),
          derived_from_media_id INTEGER REFERENCES media(id),
          derived_page INTEGER, derived_region TEXT, mime_type TEXT, notes TEXT,
          created_at TEXT DEFAULT (datetime('now')));
        CREATE TABLE media_people (media_id INTEGER NOT NULL REFERENCES media(id),
          person_id INTEGER NOT NULL REFERENCES persons(id), role TEXT,
          PRIMARY KEY (media_id, person_id));
        CREATE TABLE media_events (media_id INTEGER NOT NULL REFERENCES media(id),
          event_id INTEGER NOT NULL REFERENCES events(id),
          PRIMARY KEY (media_id, event_id));
        INSERT INTO schema_version (version) VALUES ('0.12.0');
    """)
    conn.execute("INSERT INTO persons (full_name) VALUES ('Jean MARTIN')")
    conn.commit()
    conn.close()


def test_schema_has_phase5():
    schema = (SCRIPTS / "schema.sql").read_text(encoding="utf-8")
    assert "published" in schema
    print("  OK schema has Phase 5")


def test_init_creates_phase5():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        rc, out, err = run_script("init_db.py", db_path)
        assert rc == 0
        conn = sqlite3.connect(db_path)
        for table in ["persons", "sources", "events", "relations", "places", "media"]:
            cols = {r[1] for r in conn.execute(f"PRAGMA table_info({table})")}
            assert "published" in cols, f"published missing on {table}"
        conn.close()
        print("  OK init creates Phase 5")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_publish_publier():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        rc, out, err = run_script("publish.py", db_path, "publier", "persons", "1", "--value", "1")
        assert rc == 0, f"publier failed: {err}"
        conn = sqlite3.connect(db_path)
        row = conn.execute("SELECT published FROM persons WHERE id=1").fetchone()
        conn.close()
        assert row[0] == 1
        print("  OK publish publier")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_publish_unpublier():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        run_script("publish.py", db_path, "publier", "persons", "1", "--value", "1")
        rc, out, err = run_script("publish.py", db_path, "publier", "persons", "1", "--value", "0")
        assert rc == 0
        conn = sqlite3.connect(db_path)
        row = conn.execute("SELECT published FROM persons WHERE id=1").fetchone()
        conn.close()
        assert row[0] == 0
        print("  OK publish unpublier")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_publish_stats():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        run_script("publish.py", db_path, "publier", "persons", "1", "--value", "1")
        rc, out, err = run_script("publish.py", db_path, "stats")
        assert rc == 0
        assert "persons" in out
        print("  OK publish stats")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_publish_stats_json():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        run_script("publish.py", db_path, "publier", "persons", "1", "--value", "1")
        rc, out, err = run_script("publish.py", db_path, "stats", "--json")
        assert rc == 0
        data = json.loads(out)
        assert "persons" in data
        assert data["persons"]["published"] == 1
        print("  OK publish stats --json")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_publish_snapshot():
    with tempfile.TemporaryDirectory() as tmpdir:
        db_path = str(Path(tmpdir) / "test.db")
        output = str(Path(tmpdir) / "snapshot.json")
        try:
            create_test_db(db_path)
            rc, out, err = run_script("publish.py", db_path, "snapshot", "--output", output)
            assert rc == 0, f"snapshot failed: {err}"
            data = json.loads(Path(output).read_text(encoding="utf-8"))
            assert "tables" in data
            assert "persons" in data["tables"]
            print("  OK publish snapshot")
        finally:
            Path(db_path).unlink(missing_ok=True)


def test_publish_export_site():
    with tempfile.TemporaryDirectory() as tmpdir:
        db_path = str(Path(tmpdir) / "test.db")
        output = str(Path(tmpdir) / "site")
        try:
            create_test_db(db_path)
            # Publish the deceased person and their events
            run_script("publish.py", db_path, "publier", "persons", "1", "--value", "1")
            run_script("publish.py", db_path, "publier", "events", "1", "--value", "1")
            run_script("publish.py", db_path, "publier", "events", "2", "--value", "1")
            # Also publish the living person (should be masked)
            run_script("publish.py", db_path, "publier", "persons", "2", "--value", "1")
            rc, out, err = run_script("publish.py", db_path, "export-site",
                                       "--output", output, "--titre", "Famille Test")
            assert rc == 0, f"export-site failed: {err}"
            index = Path(output) / "index.html"
            assert index.exists()
            content = index.read_text(encoding="utf-8")
            assert "Jean MARTIN" in content
            assert "Famille Test" in content
            # Living person should be masked
            assert "Marie DUPONT" not in content
            print("  OK publish export-site")
        finally:
            Path(db_path).unlink(missing_ok=True)


def test_publish_export_masks_living():
    with tempfile.TemporaryDirectory() as tmpdir:
        db_path = str(Path(tmpdir) / "test.db")
        output = str(Path(tmpdir) / "site")
        try:
            create_test_db(db_path)
            # Publish ONLY the living person
            run_script("publish.py", db_path, "publier", "persons", "2", "--value", "1")
            rc, out, err = run_script("publish.py", db_path, "export-site", "--output", output)
            assert rc == 0
            content = (Path(output) / "index.html").read_text(encoding="utf-8")
            assert "Marie DUPONT" not in content
            assert "masquée" in content or "masked" in content.lower()
            print("  OK publish export masks living")
        finally:
            Path(db_path).unlink(missing_ok=True)


def test_publish_snapshot_v0140_fts():
    with tempfile.TemporaryDirectory() as tmpdir:
        db_path = str(Path(tmpdir) / "snapshot.db")
        output = str(Path(tmpdir) / "snapshot.json")
        rc, out, err = run_script("init_db.py", db_path)
        assert rc == 0, f"init failed: {err}"
        rc, out, err = run_script("publish.py", db_path, "snapshot", "--output", output)
        assert rc == 0, f"snapshot v0.14/FTS failed: {err}"
        data = json.loads(Path(output).read_text(encoding="utf-8"))
        assert data["version"] == "0.14.0", data["version"]
        assert "persons" in data["tables"]
        assert not any(name.startswith("recherche_fts") for name in data["tables"])
        print("  OK publish snapshot v0.14 avec FTS")


def test_migrate5_dry_run():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_v0120_db(db_path)
        rc, out, err = run_script("migrate_v0120_to_v0130.py", db_path, "--essai")
        assert rc == 0, f"migrate5 dry run failed: {err}"
        conn = sqlite3.connect(db_path)
        cols = {r[1] for r in conn.execute("PRAGMA table_info(persons)")}
        conn.close()
        assert "published" not in cols
        print("  OK migrate5 dry run")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_migrate5_creates():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_v0120_db(db_path)
        rc, out, err = run_script("migrate_v0120_to_v0130.py", db_path)
        assert rc == 0, f"migrate5 failed: {err}"
        conn = sqlite3.connect(db_path)
        for table in ["persons", "sources", "events", "relations", "places", "media"]:
            cols = {r[1] for r in conn.execute(f"PRAGMA table_info({table})")}
            assert "published" in cols, f"published missing on {table} after migration"
        conn.close()
        print("  OK migrate5 creates")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_migrate5_preserves_data():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_v0120_db(db_path)
        run_script("migrate_v0120_to_v0130.py", db_path)
        conn = sqlite3.connect(db_path)
        row = conn.execute("SELECT full_name FROM persons WHERE id=1").fetchone()
        conn.close()
        assert row[0] == "Jean MARTIN"
        print("  OK migrate5 preserves data")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_genealogie_publish_command():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        rc, out, err = run_script("genealogie.py", "publish", db_path, "stats")
        assert rc == 0, f"genealogie publish failed: {err}"
        print("  OK genealogie publish command")
    finally:
        Path(db_path).unlink(missing_ok=True)


def main():
    print("Tests Phase 5 — publication et export")
    print("=" * 50)
    tests = [
        test_schema_has_phase5, test_init_creates_phase5,
        test_publish_publier, test_publish_unpublier,
        test_publish_stats, test_publish_stats_json,
        test_publish_snapshot, test_publish_snapshot_v0140_fts,
        test_publish_export_site, test_publish_export_masks_living,
        test_migrate5_dry_run, test_migrate5_creates, test_migrate5_preserves_data,
        test_genealogie_publish_command,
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
