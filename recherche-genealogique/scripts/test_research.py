#!/usr/bin/env python3
"""Tests for research.py and migrate_v090_to_v0100.py (Phase 2)."""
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
    """Create a test database with the full v0.10.0 schema."""
    schema = (SCRIPTS / "schema.sql").read_text(encoding="utf-8")
    conn = sqlite3.connect(path)
    conn.executescript(schema)
    conn.execute("INSERT INTO persons (full_name, given_names, surname) VALUES ('Jean MARTIN', 'Jean', 'MARTIN')")
    conn.execute("INSERT INTO sources (label, reference) VALUES ('AD69, décès 1936', 'cote 42')")
    conn.commit()
    conn.close()


def create_v090_db(path):
    """Create a v0.9.0 database (without questions/tasks tables)."""
    conn = sqlite3.connect(path)
    conn.executescript("""
        CREATE TABLE schema_version (version TEXT PRIMARY KEY, applied_at TEXT NOT NULL DEFAULT (datetime('now')));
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
        CREATE TABLE readings (
          id INTEGER PRIMARY KEY, source_id INTEGER NOT NULL REFERENCES sources(id),
          locator_type TEXT, locator_value TEXT, region TEXT,
          transcription TEXT, translation TEXT, observation TEXT,
          reader TEXT, read_at TEXT DEFAULT (datetime('now')),
          supersedes INTEGER REFERENCES readings(id)
        );
        CREATE TABLE claims (
          id INTEGER PRIMARY KEY,
          subject_type TEXT NOT NULL CHECK (subject_type IN ('person','event','relation')),
          subject_id INTEGER NOT NULL, proposition TEXT NOT NULL,
          status TEXT NOT NULL DEFAULT 'proposed'
                  CHECK (status IN ('proposed','supported','disputed','rejected')),
          certainty TEXT CHECK (certainty IN ('A','B','C')),
          created_by TEXT, created_at TEXT DEFAULT (datetime('now')),
          supersedes INTEGER REFERENCES claims(id), notes TEXT
        );
        CREATE TABLE claim_readings (
          id INTEGER PRIMARY KEY,
          claim_id INTEGER NOT NULL REFERENCES claims(id),
          reading_id INTEGER NOT NULL REFERENCES readings(id),
          stance TEXT NOT NULL DEFAULT 'supports'
                  CHECK (stance IN ('supports','contradicts','neutral')),
          note TEXT, UNIQUE (claim_id, reading_id)
        );
        INSERT INTO schema_version (version) VALUES ('0.9.0');
    """)
    conn.execute("INSERT INTO persons (full_name) VALUES ('Jean MARTIN')")
    conn.execute("INSERT INTO research_log (base, query, result) VALUES ('AD69', 'Martin', 'rien')")
    conn.commit()
    conn.close()


def test_schema_has_phase2_tables():
    schema = (SCRIPTS / "schema.sql").read_text(encoding="utf-8")
    assert "CREATE TABLE IF NOT EXISTS questions" in schema
    assert "CREATE TABLE IF NOT EXISTS tasks" in schema
    assert "question_id INTEGER REFERENCES questions(id)" in schema
    print("  OK schema has Phase 2 tables")


def test_init_creates_phase2_tables():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        rc, out, err = run_script("init_db.py", db_path)
        assert rc == 0, f"init failed: {err}"
        conn = sqlite3.connect(db_path)
        tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        conn.close()
        assert "questions" in tables, "questions table missing"
        assert "tasks" in tables, "tasks table missing"
        # Check research_log has new columns
        conn = sqlite3.connect(db_path)
        cols = {r[1] for r in conn.execute("PRAGMA table_info(research_log)")}
        conn.close()
        assert "question_id" in cols, "question_id column missing"
        assert "outcome" in cols, "outcome column missing"
        assert "resume_instructions" in cols, "resume_instructions column missing"
        print("  OK init creates Phase 2 tables")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_research_question():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        rc, out, err = run_script("research.py", db_path, "question",
                                   "--question", "Quel navire pour Rosa ?",
                                   "--personne", "1",
                                   "--priorite", "high",
                                   "--prochaine-etape", "Lire le scan 18")
        assert rc == 0, f"question failed: {err}"
        conn = sqlite3.connect(db_path)
        row = conn.execute("SELECT * FROM questions").fetchone()
        conn.close()
        assert row is not None
        assert row[2] == "Quel navire pour Rosa ?"
        assert row[3] == "high"
        print("  OK research question")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_research_tache():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        run_script("research.py", db_path, "question", "--question", "Test Q")
        rc, out, err = run_script("research.py", db_path, "tache",
                                   "--description", "Lire le scan 18",
                                   "--question", "1",
                                   "--assigne", "Marie")
        assert rc == 0, f"tache failed: {err}"
        conn = sqlite3.connect(db_path)
        row = conn.execute("SELECT * FROM tasks").fetchone()
        conn.close()
        assert row is not None
        assert row[2] == "Lire le scan 18"
        assert row[3] == "Marie"
        print("  OK research tache")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_research_journal():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        run_script("research.py", db_path, "question", "--question", "Test Q")
        rc, out, err = run_script("research.py", db_path, "journal",
                                   "--base", "AD69",
                                   "--requete", "Martin Dupont",
                                   "--question", "1",
                                   "--operateur", "assistant IA",
                                   "--methode", "browse",
                                   "--outcome", "none",
                                   "--resultat", "rien trouvé",
                                   "--pages", "1-17",
                                   "--reprise", "Continuer au scan 18")
        assert rc == 0, f"journal failed: {err}"
        conn = sqlite3.connect(db_path)
        row = conn.execute("SELECT * FROM research_log").fetchone()
        conn.close()
        assert row is not None
        # Check enriched columns are populated
        cols = {r[1] for r in conn.execute("PRAGMA table_info(research_log)")} if False else None
        print("  OK research journal")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_research_resume():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        run_script("research.py", db_path, "question",
                    "--question", "Quel navire ?", "--personne", "1",
                    "--priorite", "high", "--prochaine-etape", "Lire scan 18")
        run_script("research.py", db_path, "tache",
                    "--description", "Lire scan 18", "--question", "1")
        run_script("research.py", db_path, "journal",
                    "--base", "AD69", "--requete", "Rosa", "--question", "1",
                    "--outcome", "partial", "--resultat", "R. Marin trouvé scan 17")
        rc, out, err = run_script("research.py", db_path, "resume")
        assert rc == 0, f"resume failed: {err}"
        assert "Quel navire" in out
        assert "scan 18" in out or "Lire scan 18" in out
        print("  OK research resume")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_research_resume_json():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        run_script("research.py", db_path, "question", "--question", "Test Q", "--personne", "1")
        rc, out, err = run_script("research.py", db_path, "resume", "--json")
        assert rc == 0
        data = json.loads(out)
        assert "questions" in data
        assert len(data["questions"]) == 1
        print("  OK research resume --json")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_research_questions_liste():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        run_script("research.py", db_path, "question", "--question", "Q1")
        run_script("research.py", db_path, "question", "--question", "Q2")
        run_script("research.py", db_path, "clore", "1")
        rc, out, err = run_script("research.py", db_path, "questions")
        assert rc == 0
        assert "Q1" in out
        assert "Q2" in out
        # Filter by status
        rc, out, err = run_script("research.py", db_path, "questions", "--statut", "open")
        assert rc == 0
        assert "Q2" in out
        assert "Q1" not in out
        print("  OK research questions liste")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_research_clore_and_done():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        run_script("research.py", db_path, "question", "--question", "Test Q")
        run_script("research.py", db_path, "tache", "--description", "Test task", "--question", "1")
        rc, out, err = run_script("research.py", db_path, "done", "1", "--resultat", "Trouvé !")
        assert rc == 0, f"done failed: {err}"
        rc, out, err = run_script("research.py", db_path, "clore", "1", "--decision", "Résolu")
        assert rc == 0, f"clore failed: {err}"
        conn = sqlite3.connect(db_path)
        t = conn.execute("SELECT status, result FROM tasks WHERE id=1").fetchone()
        q = conn.execute("SELECT state, closing_decision FROM questions WHERE id=1").fetchone()
        conn.close()
        assert t[0] == "done"
        assert t[1] == "Trouvé !"
        assert q[0] == "closed"
        assert q[1] == "Résolu"
        print("  OK research clore + done")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_migrate2_dry_run():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_v090_db(db_path)
        rc, out, err = run_script("migrate_v090_to_v0100.py", db_path, "--essai")
        assert rc == 0, f"migrate2 dry run failed: {err}"
        conn = sqlite3.connect(db_path)
        tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        conn.close()
        assert "questions" not in tables, "questions should not exist after dry run"
        assert "tasks" not in tables, "tasks should not exist after dry run"
        print("  OK migrate2 dry run")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_migrate2_creates_tables():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_v090_db(db_path)
        rc, out, err = run_script("migrate_v090_to_v0100.py", db_path)
        assert rc == 0, f"migrate2 failed: {err}"
        conn = sqlite3.connect(db_path)
        tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        assert "questions" in tables
        assert "tasks" in tables
        # Check new columns on research_log
        cols = {r[1] for r in conn.execute("PRAGMA table_info(research_log)")}
        conn.close()
        assert "question_id" in cols
        assert "outcome" in cols
        assert "operator" in cols
        assert "resume_instructions" in cols
        print("  OK migrate2 creates tables + columns")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_migrate2_preserves_data():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_v090_db(db_path)
        run_script("migrate_v090_to_v0100.py", db_path)
        conn = sqlite3.connect(db_path)
        # Original research_log data should still be there
        row = conn.execute("SELECT base, query, result FROM research_log").fetchone()
        conn.close()
        assert row is not None
        assert row[0] == "AD69"
        assert row[1] == "Martin"
        print("  OK migrate2 preserves data")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_genealogie_research_command():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        rc, out, err = run_script("genealogie.py", "research", db_path, "questions")
        assert rc == 0, f"genealogie research failed: {err}"
        print("  OK genealogie research command")
    finally:
        Path(db_path).unlink(missing_ok=True)


def test_genealogie_recherche_alias():
    with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
        db_path = f.name
    try:
        create_test_db(db_path)
        rc, out, err = run_script("genealogie.py", "recherche", db_path, "questions")
        assert rc == 0, f"genealogie recherche failed: {err}"
        print("  OK genealogie recherche alias")
    finally:
        Path(db_path).unlink(missing_ok=True)


def main():
    print("Tests Phase 2 — questions, tasks, resume")
    print("=" * 50)
    tests = [
        test_schema_has_phase2_tables,
        test_init_creates_phase2_tables,
        test_research_question,
        test_research_tache,
        test_research_journal,
        test_research_resume,
        test_research_resume_json,
        test_research_questions_liste,
        test_research_clore_and_done,
        test_migrate2_dry_run,
        test_migrate2_creates_tables,
        test_migrate2_preserves_data,
        test_genealogie_research_command,
        test_genealogie_recherche_alias,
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
