#!/usr/bin/env python3
"""Tests for places.py, semantic_dates.py and migrate_v0100_to_v0110.py (Phase 3)."""
import json
import sqlite3
import subprocess
import sys
import tempfile
from pathlib import Path

SCRIPTS = Path(__file__).parent
sys.path.insert(0, str(SCRIPTS))

from semantic_dates import (parse_semantic_date, format_semantic_date,
                             year_range, contains_year, normalize_date_input)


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
    conn.execute("INSERT INTO events (person_id, kind, date, place) VALUES (1, 'décès', '1936', 'Lyon')")
    conn.commit()
    conn.close()


def create_v0100_db(path):
    """Create a v0.10.0 database (without places table, without date_semantic columns)."""
    conn = sqlite3.connect(path)
    conn.executescript("""
        CREATE TABLE schema_version (version TEXT PRIMARY KEY, applied_at TEXT NOT NULL DEFAULT (datetime('now')));
        CREATE TABLE persons (id INTEGER PRIMARY KEY, gedcom_id TEXT, full_name TEXT NOT NULL,
          given_names TEXT, surname TEXT, birth_name TEXT, sex TEXT, notes TEXT);
        CREATE TABLE sources (id INTEGER PRIMARY KEY, label TEXT NOT NULL, url TEXT,
          reference TEXT, local_file TEXT, consulted TEXT);
        CREATE TABLE events (id INTEGER PRIMARY KEY, person_id INTEGER NOT NULL REFERENCES persons(id),
          kind TEXT NOT NULL, date TEXT, place TEXT, details TEXT);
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
        INSERT INTO schema_version (version) VALUES ('0.10.0');
    """)
    conn.execute("INSERT INTO persons (full_name) VALUES ('Jean MARTIN')")
    conn.execute("INSERT INTO events (person_id, kind, date, place) VALUES (1, 'décès', '1936', 'Lyon')")
    conn.commit()
    conn.close()


# --- semantic_dates unit tests ---

def test_parse_exact_year():
    p = parse_semantic_date("1936")
    assert p is not None and p["type"] == "exact" and p["year"] == 1936
    print("  OK parse exact year")


def test_parse_exact_day():
    p = parse_semantic_date("1936-05-08")
    assert p is not None and p["type"] == "exact" and p["day"] == 8
    print("  OK parse exact day")


def test_parse_about():
    p = parse_semantic_date("about:1936")
    assert p is not None and p["type"] == "about"
    p2 = parse_semantic_date("vers 1936")
    assert p2 is not None and p2["type"] == "about"
    print("  OK parse about")


def test_parse_before_after():
    p = parse_semantic_date("before:1900")
    assert p is not None and p["type"] == "before"
    p2 = parse_semantic_date("after:1850")
    assert p2 is not None and p2["type"] == "after"
    print("  OK parse before/after")


def test_parse_between():
    p = parse_semantic_date("between:1900:1910")
    assert p is not None and p["type"] == "between"
    assert p["from"] == "1900" and p["to"] == "1910"
    print("  OK parse between")


def test_parse_period():
    p = parse_semantic_date("from:1940:1945")
    assert p is not None and p["type"] == "period"
    print("  OK parse period")


def test_parse_alternatives():
    p = parse_semantic_date("alt:1936:1937")
    assert p is not None and p["type"] == "alternatives"
    assert "1936" in p["values"] and "1937" in p["values"]
    p2 = parse_semantic_date("1936|1937")
    assert p2 is not None and p2["type"] == "alternatives"
    print("  OK parse alternatives")


def test_format_roundtrip():
    for text in ["1936", "1936-05-08", "about:1936", "before:1900",
                  "after:1850", "between:1900:1910", "from:1940:1945"]:
        p = parse_semantic_date(text)
        assert p is not None, f"failed to parse: {text}"
        formatted = format_semantic_date(p)
        p2 = parse_semantic_date(formatted)
        assert p2 is not None, f"failed to reparse: {formatted}"
    print("  OK format roundtrip")


def test_year_range():
    p = parse_semantic_date("between:1900:1910")
    assert year_range(p) == (1900, 1910)
    p2 = parse_semantic_date("1936")
    assert year_range(p2) == (1936, 1936)
    print("  OK year_range")


def test_contains_year():
    p = parse_semantic_date("between:1900:1910")
    assert contains_year(p, 1905) is True
    assert contains_year(p, 1895) is False
    assert contains_year(p, 1915) is False
    print("  OK contains_year")


def test_normalize_date_input():
    d, sem, orig = normalize_date_input("about:1936")
    assert sem == "about:1936"
    assert orig == "about:1936"
    d2, sem2, orig2 = normalize_date_input("1936-05-08")
    assert d2 == "1936-05-08"
    assert sem2 == "1936-05-08"
    print("  OK normalize_date_input")


# --- places.py integration tests ---

def test_schema_has_phase3():
    schema = (SCRIPTS / "schema.sql").read_text(encoding="utf-8")
    assert "CREATE TABLE IF NOT EXISTS places" in schema
    assert "date_semantic" in schema
    assert "date_original" in schema
    assert "place_id" in schema
    print("  OK schema has Phase 3")


def test_init_creates_phase3():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        rc, out, err = run_script("init_db.py", db_path)
        assert rc == 0
        conn = sqlite3.connect(db_path)
        tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        cols = {r[1] for r in conn.execute("PRAGMA table_info(events)")}
        conn.close()
        assert "places" in tables
        assert "date_semantic" in cols
        assert "date_original" in cols
        assert "place_id" in cols
        print("  OK init creates Phase 3")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_places_lieu():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        rc, out, err = run_script("places.py", db_path, "lieu",
                                   "--nom", "Lyon", "--lat", "45.76", "--lon", "4.83")
        assert rc == 0, f"lieu failed: {err}"
        conn = sqlite3.connect(db_path)
        row = conn.execute("SELECT * FROM places").fetchone()
        conn.close()
        assert row is not None
        assert row[1] == "Lyon"
        print("  OK places lieu")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_places_hierarchy():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        run_script("places.py", db_path, "lieu", "--nom", "Rhône")
        rc, out, err = run_script("places.py", db_path, "lieu",
                                   "--nom", "Lyon", "--parent", "1")
        assert rc == 0
        conn = sqlite3.connect(db_path)
        row = conn.execute("SELECT name, parent_place_id FROM places WHERE name='Lyon'").fetchone()
        conn.close()
        assert row[1] == 1
        print("  OK places hierarchy")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_places_date_semantic():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        rc, out, err = run_script("places.py", db_path, "date", "1", "--valeur", "about:1936")
        assert rc == 0, f"date failed: {err}"
        conn = sqlite3.connect(db_path)
        row = conn.execute("SELECT date_semantic, date_original FROM events WHERE id=1").fetchone()
        conn.close()
        assert row[0] == "about:1936"
        print("  OK places date semantic")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_places_date_between():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        rc, out, err = run_script("places.py", db_path, "date", "1", "--valeur", "between:1900:1910")
        assert rc == 0
        conn = sqlite3.connect(db_path)
        row = conn.execute("SELECT date_semantic FROM events WHERE id=1").fetchone()
        conn.close()
        assert row[0] == "between:1900:1910"
        print("  OK places date between")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_places_lier_lieu():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        run_script("places.py", db_path, "lieu", "--nom", "Lyon")
        rc, out, err = run_script("places.py", db_path, "lier-lieu", "1", "1")
        assert rc == 0, f"lier-lieu failed: {err}"
        conn = sqlite3.connect(db_path)
        row = conn.execute("SELECT place_id FROM events WHERE id=1").fetchone()
        conn.close()
        assert row[0] == 1
        print("  OK places lier-lieu")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_places_evenements():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        run_script("places.py", db_path, "lieu", "--nom", "Lyon")
        run_script("places.py", db_path, "lier-lieu", "1", "1")
        rc, out, err = run_script("places.py", db_path, "evenements", "--lieu", "1")
        assert rc == 0
        assert "MARTIN" in out or "décès" in out
        print("  OK places evenements")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_migrate3_dry_run():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_v0100_db(db_path)
        rc, out, err = run_script("migrate_v0100_to_v0110.py", db_path, "--essai")
        assert rc == 0, f"migrate3 dry run failed: {err}"
        conn = sqlite3.connect(db_path)
        tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        conn.close()
        assert "places" not in tables
        print("  OK migrate3 dry run")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_migrate3_creates():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_v0100_db(db_path)
        rc, out, err = run_script("migrate_v0100_to_v0110.py", db_path)
        assert rc == 0, f"migrate3 failed: {err}"
        conn = sqlite3.connect(db_path)
        tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        cols = {r[1] for r in conn.execute("PRAGMA table_info(events)")}
        conn.close()
        assert "places" in tables
        assert "date_semantic" in cols
        assert "date_original" in cols
        assert "place_id" in cols
        print("  OK migrate3 creates")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_migrate3_preserves_data():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_v0100_db(db_path)
        run_script("migrate_v0100_to_v0110.py", db_path)
        conn = sqlite3.connect(db_path)
        row = conn.execute("SELECT date, place FROM events WHERE id=1").fetchone()
        conn.close()
        assert row[0] == "1936"
        assert row[1] == "Lyon"
        print("  OK migrate3 preserves data")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_genealogie_places_command():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        rc, out, err = run_script("genealogie.py", "places", db_path, "lieux")
        assert rc == 0, f"genealogie places failed: {err}"
        print("  OK genealogie places command")
    finally:
        Path(db_path).unlink(missing_ok=True)


def main():
    print("Tests Phase 3 — dates sémantiques et lieux")
    print("=" * 50)
    tests = [
        test_parse_exact_year, test_parse_exact_day, test_parse_about,
        test_parse_before_after, test_parse_between, test_parse_period,
        test_parse_alternatives, test_format_roundtrip, test_year_range,
        test_contains_year, test_normalize_date_input,
        test_schema_has_phase3, test_init_creates_phase3,
        test_places_lieu, test_places_hierarchy, test_places_date_semantic,
        test_places_date_between, test_places_lier_lieu, test_places_evenements,
        test_migrate3_dry_run, test_migrate3_creates, test_migrate3_preserves_data,
        test_genealogie_places_command,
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
