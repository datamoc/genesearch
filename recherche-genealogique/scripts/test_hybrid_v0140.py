#!/usr/bin/env python3
"""Tests for the hybrid v0.14.0 schema and its v0.13.0 migration."""
import json
import sqlite3
import subprocess
import sys
import tempfile
from pathlib import Path

SCRIPTS = Path(__file__).parent
sys.path.insert(0, str(SCRIPTS))

from migrate_v0130_to_v0140 import derived_bounds  # noqa: E402

SCHEMA_TEXT = (SCRIPTS / "schema.sql").read_text(encoding="utf-8")
CORE_SCHEMA = SCHEMA_TEXT.split("-- Extension hybride v0.14.0", 1)[0]
MIGRATION = SCRIPTS / "migrate_v0130_to_v0140.py"


def run_script(script, *args, timeout=20):
    return subprocess.run(
        [sys.executable, str(SCRIPTS / script), "--lang", "fr", *map(str, args)],
        capture_output=True, text=True, timeout=timeout,
    )


def connect(path, schema=SCHEMA_TEXT):
    conn = sqlite3.connect(str(path))
    conn.execute("PRAGMA foreign_keys = ON")
    conn.executescript(schema)
    return conn


def seed_v0130(conn):
    conn.execute("""INSERT INTO persons(id, full_name, given_names, surname, sex, published)
                    VALUES (1, 'Jean MARTIN', 'Jean', 'MARTIN', 'M', 1),
                           (2, 'Marie DURAND', 'Marie', 'DURAND', 'F', 1),
                           (3, 'Enfant MARTIN', 'Enfant', 'MARTIN', 'U', 0)""")
    conn.execute("INSERT INTO sources(id, label, published) VALUES (1, 'AD test', 1)")
    conn.execute("""INSERT INTO events(id, person_id, kind, date, date_semantic, place, published)
                    VALUES (1, 1, 'naissance', '1900', '1900', 'Lyon', 1),
                           (2, 1, 'décès', '1980-03-04', '1980-03-04', 'Paris', 1),
                           (3, 1, 'mariage', '1925', 'between:1920:1930', 'Lyon', 1),
                           (4, 2, 'mariage', '1925', 'between:1920:1930', 'Lyon', 1)""")
    conn.execute("""INSERT INTO relations(id, person_a, person_b, kind, published)
                    VALUES (1, 1, 2, 'époux', 1),
                           (2, 1, 3, 'parent', 0),
                           (3, 2, 3, 'parent', 0)""")
    conn.execute("""INSERT INTO evidence(id, claim, event_id, relation_id, source_id, certainty, reader, notes)
                    VALUES (1, 'Décès de Jean', 2, NULL, 1, 'A', 'Marie', '« lecture »')""")
    conn.execute("INSERT INTO research_log(base, query, result) VALUES ('AD', 'Martin', 'rien')")
    conn.execute("""INSERT INTO readings(id, source_id, locator_type, locator_value, transcription, reader)
                    VALUES (1, 1, 'scan', '17', 'Décédé le 4 mars 1980', 'Marie')""")
    conn.execute("""INSERT INTO claims(id, subject_type, subject_id, proposition, certainty)
                    VALUES (1, 'event', 2, 'Décès en 1980', 'A')""")
    conn.execute("INSERT INTO claim_readings(claim_id, reading_id, stance) VALUES (1, 1, 'supports')")
    conn.commit()


def make_v0130(path):
    conn = connect(path, CORE_SCHEMA)
    try:
        seed_v0130(conn)
    finally:
        conn.close()


def object_names(conn):
    return {row[0]: row[1] for row in conn.execute(
        "SELECT name, type FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'")}


def test_init_creates_hybrid_schema():
    with tempfile.TemporaryDirectory() as directory:
        db = Path(directory) / "new.db"
        result = run_script("init_db.py", db)
        assert result.returncode == 0, result.stderr
        conn = sqlite3.connect(str(db))
        try:
            objects = object_names(conn)
            for name in ("event_date_bounds", "union_details", "parentage_details",
                         "citation_details", "reading_targets", "suggestions_ia"):
                assert objects.get(name) == "table", (name, objects.get(name))
            for name in ("personnes", "unions", "union_conjoints", "union_parent_links",
                         "union_enfants", "citations", "liens_citations"):
                assert objects.get(name) == "view", (name, objects.get(name))
            versions = {row[0] for row in conn.execute("SELECT version FROM schema_version")}
            assert "0.14.0" in versions
            # FTS5 is optional; this test environment provides it.
            assert objects.get("recherche_fts") == "table"
        finally:
            conn.close()
    print("  OK init creates hybrid schema")


def test_hybrid_views_and_date_bounds():
    with tempfile.TemporaryDirectory() as directory:
        db = Path(directory) / "views.db"
        conn = connect(db)
        try:
            seed_v0130(conn)
            conn.execute("INSERT INTO event_date_bounds(event_id, date_min, date_max) VALUES (1, '1900-01-01', '1900-12-31')")
            conn.execute("INSERT INTO union_details(relation_id, type_union, date_min, date_max, lieu) VALUES (1, 'union_libre', '1920-01-01', '1930-12-31', 'Lyon')")
            conn.execute("INSERT INTO parentage_details(relation_id, lien_type) VALUES (2, 'biologique'), (3, 'adoptif')")
            conn.execute("INSERT INTO media(id, filename, sha256) VALUES (1, 'scan.jpg', 'abc123')")
            conn.execute("INSERT INTO citation_details(reading_id, qualite, media_id) VALUES (1, 'primaire', 1)")
            person = conn.execute("SELECT naissance_texte, naissance_min, naissance_max, deces_texte FROM personnes WHERE id = 1").fetchone()
            assert person == ("1900", "1900-01-01", "1900-12-31", "1980-03-04"), person
            union = conn.execute("SELECT type_union, date_min, date_max, lieu FROM unions WHERE id = 1").fetchone()
            assert union == ("union_libre", "1920-01-01", "1930-12-31", "Lyon"), union
            children = conn.execute("SELECT lien_pere, lien_mere FROM union_enfants WHERE union_id = 1 AND enfant_id = 3").fetchone()
            assert children == ("biologique", "adoptif"), children
            citation = conn.execute("SELECT qualite, media_chemin, media_sha256 FROM citations WHERE id = 1").fetchone()
            assert citation == ("primaire", "scan.jpg", "abc123"), citation
            assert conn.execute("PRAGMA foreign_key_check").fetchall() == []
        finally:
            conn.close()
    print("  OK hybrid views and date bounds")


def test_views_keep_event_and_union_facts_consistent():
    with tempfile.TemporaryDirectory() as directory:
        db = Path(directory) / "consistent-views.db"
        conn = connect(db)
        try:
            seed_v0130(conn)
            conn.execute("UPDATE events SET date = 'vers 1900', date_semantic = 'about:1900' WHERE id = 1")
            conn.execute("UPDATE events SET date = 'vers 1980', date_semantic = 'about:1980' WHERE id = 2")
            conn.execute("""INSERT INTO events(id, person_id, kind, date, date_semantic, place, published)
                            VALUES (5, 1, 'naissance', '1901-02-03', '1901-02-03', 'Lyon 3', 1),
                                   (6, 1, 'décès', '1981-04-05', '1981-04-05', 'Paris 5', 1)""")
            conn.execute("""INSERT INTO event_date_bounds(event_id, date_min, date_max)
                            VALUES (5, '1901-02-03', '1901-02-03'),
                                   (6, '1981-04-05', '1981-04-05')""")
            person = conn.execute("""SELECT naissance_texte, naissance_min, naissance_max,
                                            naissance_lieu, deces_texte, deces_min,
                                            deces_max, deces_lieu
                                     FROM personnes WHERE id = 1""").fetchone()
            assert person == ("vers 1900", None, None, "Lyon",
                              "vers 1980", None, None, "Paris"), person

            # A personal marriage event is not an explicit fact of this couple.
            conn.execute("""INSERT INTO relations(id, person_a, person_b, kind, published)
                            VALUES (4, 1, 3, 'époux', 1)""")
            conn.execute("""INSERT INTO events(id, person_id, kind, date, date_semantic, place, published)
                            VALUES (7, 3, 'mariage', '1910', '1910', 'Ailleurs', 1)""")
            union = conn.execute("SELECT date_texte, lieu FROM unions WHERE id = 4").fetchone()
            assert union == (None, None), union
            conn.execute("""INSERT INTO union_details(relation_id, date_texte, lieu)
                            VALUES (4, '1910', 'Ailleurs')""")
            union = conn.execute("SELECT date_texte, lieu FROM unions WHERE id = 4").fetchone()
            assert union == ("1910", "Ailleurs"), union
        finally:
            conn.close()
    print("  OK views keep event and union facts consistent")


def test_reading_targets_integrity():
    with tempfile.TemporaryDirectory() as directory:
        db = Path(directory) / "targets.db"
        conn = connect(db)
        try:
            seed_v0130(conn)
            conn.execute("INSERT INTO reading_targets(reading_id, target_key, person_id, field_name) VALUES (1, 'person:1', 1, '')")
            try:
                conn.execute("INSERT INTO reading_targets(reading_id, target_key, person_id, field_name) VALUES (1, 'person:1', 1, '')")
                raise AssertionError("duplicate target accepted")
            except sqlite3.IntegrityError:
                pass
            try:
                conn.execute("INSERT INTO reading_targets(reading_id, target_key, person_id, event_id) VALUES (1, 'person:1', 1, 2)")
                raise AssertionError("two targets accepted")
            except sqlite3.IntegrityError:
                pass
            try:
                conn.execute("INSERT INTO reading_targets(reading_id, target_key, person_id) VALUES (1, 'event:1', 1)")
                raise AssertionError("mismatched target key accepted")
            except sqlite3.IntegrityError:
                pass
            conn.execute("INSERT INTO reading_targets(reading_id, target_key, person_id, field_name) VALUES (1, 'person:1', 1, 'naissance')")
            link = conn.execute("SELECT cible_type, cible_id, champ FROM liens_citations WHERE citation_id = 1 AND champ = 'naissance'").fetchone()
            assert link == ("personne", 1, "naissance"), link
        finally:
            conn.close()
    print("  OK reading target integrity")


def test_suggestions_ia_integrity():
    with tempfile.TemporaryDirectory() as directory:
        db = Path(directory) / "suggestions.db"
        conn = connect(db)
        try:
            seed_v0130(conn)
            conn.execute("""INSERT INTO suggestions_ia(
                              type_action, cible_type, payload_json, modele_ia)
                            VALUES ('creer_personne', 'personne', '{}', 'test')""")
            conn.execute("""INSERT INTO suggestions_ia(
                              type_action, cible_type, cible_id, person_id,
                              payload_json, modele_ia)
                            VALUES ('modifier_personne', 'personne', 1, 1, '{}', 'test')""")
            try:
                conn.execute("""INSERT INTO suggestions_ia(
                                  type_action, cible_type, cible_id, event_id,
                                  payload_json, modele_ia)
                                VALUES ('modifier_personne', 'personne', 1, 2, '{}', 'test')""")
                raise AssertionError("mismatched suggestion target accepted")
            except sqlite3.IntegrityError:
                pass
            try:
                conn.execute("""INSERT INTO suggestions_ia(
                                  type_action, cible_type, cible_id, person_id, event_id,
                                  payload_json, modele_ia)
                                VALUES ('modifier_personne', 'personne', 1, 1, 2, '{}', 'test')""")
                raise AssertionError("multiple suggestion targets accepted")
            except sqlite3.IntegrityError:
                pass
            assert conn.execute("SELECT COUNT(*) FROM suggestions_ia").fetchone()[0] == 2
        finally:
            conn.close()
    print("  OK suggestions IA integrity")


def test_derived_bounds_are_conservative():
    assert derived_bounds("1900", "1900") == ("1900-01-01", "1900-12-31", "derivee_date_semantic")
    assert derived_bounds("1925", "between:1920:1930") == ("1920-01-01", "1930-12-31", "derivee_date_semantic")
    assert derived_bounds("1936", "about:1936") is None
    assert derived_bounds("01 JAN 1810", None) is None
    assert derived_bounds(None, "before:1900") == (None, "1899-12-31", "derivee_date_semantic")
    assert derived_bounds(None, "before:1900-05") == (None, "1900-04-30", "derivee_date_semantic")
    assert derived_bounds(None, "before:1900-05-08") == (None, "1900-05-07", "derivee_date_semantic")
    assert derived_bounds(None, "after:1850") == ("1851-01-01", None, "derivee_date_semantic")
    assert derived_bounds(None, "after:1850-05") == ("1850-06-01", None, "derivee_date_semantic")
    assert derived_bounds(None, "after:1850-05-08") == ("1850-05-09", None, "derivee_date_semantic")
    assert derived_bounds(None, "after:2000-02-29") == ("2000-03-01", None, "derivee_date_semantic")
    assert derived_bounds("0000", "0000") is None
    assert derived_bounds("0000", None) is None
    assert derived_bounds(None, "before:1900-02-29") is None
    assert derived_bounds(None, "before:0001") is None
    assert derived_bounds(None, "before:0001-01") is None
    assert derived_bounds(None, "before:0001-01-01") is None
    assert derived_bounds(None, "after:9999") is None
    assert derived_bounds(None, "after:9999-12") is None
    assert derived_bounds(None, "after:9999-12-31") is None
    print("  OK conservative derived bounds")


def test_migration_help():
    result = run_script(MIGRATION.name, "--help")
    assert result.returncode == 0, result.stderr
    assert "--fts-only" in result.stdout
    print("  OK migration help")


def test_migration_dry_run_rolls_back():
    with tempfile.TemporaryDirectory() as directory:
        db = Path(directory) / "dry.db"
        make_v0130(db)
        before = sqlite3.connect(str(db))
        before_objects = object_names(before)
        before_counts = before.execute("SELECT COUNT(*) FROM persons").fetchone()[0]
        before.close()
        result = run_script(MIGRATION.name, db, "--essai")
        assert result.returncode == 0, result.stderr
        conn = sqlite3.connect(str(db))
        try:
            assert object_names(conn) == before_objects
            assert conn.execute("SELECT COUNT(*) FROM persons").fetchone()[0] == before_counts
            assert not conn.execute("SELECT 1 FROM schema_version WHERE version = '0.14.0'").fetchone()
        finally:
            conn.close()
        assert not list(Path(directory).glob("*.bak"))
    print("  OK migration dry run rolls back")


def test_migration_backup_preserves_data_and_builds_fts():
    with tempfile.TemporaryDirectory() as directory:
        db = Path(directory) / "real.db"
        backup = Path(directory) / "before.db"
        make_v0130(db)
        result = run_script(MIGRATION.name, db, "--backup", backup)
        assert result.returncode == 0, result.stderr
        assert backup.is_file()
        old = sqlite3.connect(str(backup))
        try:
            assert not old.execute("SELECT 1 FROM schema_version WHERE version = '0.14.0'").fetchone()
            assert old.execute("SELECT COUNT(*) FROM evidence").fetchone()[0] == 1
        finally:
            old.close()
        conn = sqlite3.connect(str(db))
        try:
            assert conn.execute("SELECT COUNT(*) FROM evidence").fetchone()[0] == 1
            assert conn.execute("SELECT COUNT(*) FROM research_log").fetchone()[0] == 1
            assert conn.execute("SELECT COUNT(*) FROM union_details").fetchone()[0] == 1
            assert conn.execute("SELECT COUNT(*) FROM parentage_details").fetchone()[0] == 2
            assert conn.execute("SELECT COUNT(*) FROM reading_targets").fetchone()[0] == 1
            assert conn.execute("SELECT COUNT(*) FROM event_date_bounds").fetchone()[0] == 4
            assert conn.execute("SELECT 1 FROM schema_version WHERE version = '0.14.0'").fetchone()
            rows = conn.execute("SELECT cible_id FROM recherche_fts WHERE recherche_fts MATCH ?", ("Jean",)).fetchall()
            assert rows, "FTS did not find the seeded person"
            assert conn.execute("PRAGMA foreign_key_check").fetchall() == []
        finally:
            conn.close()
        # A second run is an idempotent no-op and does not need another backup.
        again = run_script(MIGRATION.name, db, "--backup", Path(directory) / "second.db")
        assert again.returncode == 0, again.stderr
        assert not (Path(directory) / "second.db").exists()
    print("  OK migration backup, data preservation, FTS and idempotence")


def test_fts_only_installs_and_repairs():
    with tempfile.TemporaryDirectory() as directory:
        db = Path(directory) / "fts-repair.db"
        make_v0130(db)
        first_backup = Path(directory) / "first.db"
        result = run_script(MIGRATION.name, db, "--sans-fts", "--backup", first_backup)
        assert result.returncode == 0, result.stderr
        conn = sqlite3.connect(str(db))
        try:
            assert conn.execute("SELECT 1 FROM schema_version WHERE version = '0.14.0'").fetchone()
            assert object_names(conn).get("recherche_fts") is None
        finally:
            conn.close()

        # The ordinary idempotent rerun does not claim to repair a missing FTS.
        noop_backup = Path(directory) / "noop.db"
        noop = run_script(MIGRATION.name, db, "--backup", noop_backup)
        assert noop.returncode == 0, noop.stderr
        assert not noop_backup.exists()

        dry_backup = Path(directory) / "dry-repair.db"
        dry = run_script(MIGRATION.name, db, "--fts-only", "--essai",
                         "--backup", dry_backup)
        assert dry.returncode == 0, dry.stderr
        assert not dry_backup.exists()
        conn = sqlite3.connect(str(db))
        try:
            assert object_names(conn).get("recherche_fts") is None
        finally:
            conn.close()

        repair_backup = Path(directory) / "before-repair.db"
        repaired = run_script(MIGRATION.name, db, "--fts-only",
                              "--backup", repair_backup)
        assert repaired.returncode == 0, repaired.stderr
        assert repair_backup.is_file()
        conn = sqlite3.connect(str(db))
        try:
            assert object_names(conn).get("recherche_fts") == "table"
            assert object_names(conn).get("trg_events_fts_person_ai") == "trigger"
            assert conn.execute("""SELECT 1 FROM recherche_fts
                                   WHERE recherche_fts MATCH 'Lyon'
                                     AND cible_type = 'personne' AND cible_id = 1""").fetchone()
            assert conn.execute("SELECT COUNT(*) FROM evidence").fetchone()[0] == 1
            assert conn.execute("PRAGMA foreign_key_check").fetchall() == []
        finally:
            conn.close()
        old = sqlite3.connect(str(repair_backup))
        try:
            assert old.execute("SELECT 1 FROM schema_version WHERE version = '0.14.0'").fetchone()
            assert object_names(old).get("recherche_fts") is None
        finally:
            old.close()

        # Repair also replaces missing or stale triggers on an existing FTS.
        conn = sqlite3.connect(str(db))
        conn.execute("DROP TRIGGER trg_events_fts_person_ai")
        conn.commit()
        conn.close()
        second_backup = Path(directory) / "before-second-repair.db"
        again = run_script(MIGRATION.name, db, "--fts-only",
                           "--backup", second_backup)
        assert again.returncode == 0, again.stderr
        conn = sqlite3.connect(str(db))
        try:
            assert object_names(conn).get("trg_events_fts_person_ai") == "trigger"
            assert conn.execute("""SELECT 1 FROM recherche_fts
                                   WHERE recherche_fts MATCH 'Lyon'
                                     AND cible_type = 'personne' AND cible_id = 1""").fetchone()
        finally:
            conn.close()
    print("  OK FTS-only install, dry run, backup and trigger repair")


def test_migration_rejects_old_version_and_object_conflicts():
    with tempfile.TemporaryDirectory() as directory:
        old_db = Path(directory) / "old.db"
        make_v0130(old_db)
        wrong_target = run_script(MIGRATION.name, old_db, "--fts-only", "--essai")
        assert wrong_target.returncode == 1
        incompatible = run_script(MIGRATION.name, old_db, "--fts-only", "--sans-fts")
        assert incompatible.returncode == 2
        conn = sqlite3.connect(str(old_db))
        conn.execute("DELETE FROM schema_version")
        conn.commit()
        conn.close()
        result = run_script(MIGRATION.name, old_db, "--essai")
        assert result.returncode == 1
        assert "migrate6" in result.stderr or "version" in result.stderr.lower()

        conflict_db = Path(directory) / "conflict.db"
        make_v0130(conflict_db)
        conn = sqlite3.connect(str(conflict_db))
        conn.execute("CREATE TABLE unions(id INTEGER)")
        conn.commit()
        conn.close()
        result = run_script(MIGRATION.name, conflict_db, "--essai")
        assert result.returncode == 1
        conn = sqlite3.connect(str(conflict_db))
        try:
            assert not conn.execute("SELECT 1 FROM schema_version WHERE version = '0.14.0'").fetchone()
        finally:
            conn.close()
    print("  OK migration rejects unsafe sources")


def test_fts_triggers_follow_writes():
    with tempfile.TemporaryDirectory() as directory:
        db = Path(directory) / "fts.db"
        result = run_script("init_db.py", db)
        assert result.returncode == 0, result.stderr
        conn = sqlite3.connect(str(db))
        conn.execute("PRAGMA foreign_keys = ON")

        def match(term, cible_type, cible_id):
            return conn.execute("""SELECT 1 FROM recherche_fts
                                   WHERE recherche_fts MATCH ?
                                     AND cible_type = ? AND cible_id = ?""",
                                (term, cible_type, cible_id)).fetchone()

        try:
            conn.execute("""INSERT INTO persons(id, full_name, notes)
                            VALUES (1, 'Alice Example', 'note unique'),
                                   (2, 'Bob Example', 'autre note')""")
            conn.execute("""INSERT INTO events(id, person_id, kind, place, details)
                            VALUES (1, 1, 'résidence', 'Lyon', 'document unique')""")
            assert match("Alice", "personne", 1)
            assert match("Lyon", "personne", 1)
            assert match("Lyon", "evenement", 1)
            assert match("unique", "evenement", 1)

            conn.execute("UPDATE persons SET full_name = 'Alicia Example' WHERE id = 1")
            assert not match("Alice", "personne", 1)
            assert match("Alicia", "personne", 1)
            assert match("Lyon", "personne", 1)

            conn.execute("UPDATE events SET place = 'Paris' WHERE id = 1")
            assert not match("Lyon", "personne", 1)
            assert match("Paris", "personne", 1)
            assert match("Paris", "evenement", 1)
            assert conn.execute("""SELECT COUNT(*) FROM recherche_fts
                                   WHERE cible_type = 'personne' AND cible_id = 1""").fetchone()[0] == 1

            conn.execute("UPDATE events SET person_id = 2 WHERE id = 1")
            assert not match("Paris", "personne", 1)
            assert match("Paris", "personne", 2)
            assert conn.execute("""SELECT COUNT(*) FROM recherche_fts
                                   WHERE cible_type = 'personne' AND cible_id = 2""").fetchone()[0] == 1

            try:
                conn.execute("DELETE FROM persons WHERE id = 2")
                raise AssertionError("person delete ignored the event foreign key")
            except sqlite3.IntegrityError:
                pass

            conn.execute("DELETE FROM events WHERE id = 1")
            assert not match("Paris", "evenement", 1)
            assert not match("Paris", "personne", 2)
            assert match("Bob", "personne", 2)
            conn.execute("DELETE FROM persons WHERE id IN (1, 2)")
            assert not conn.execute("""SELECT 1 FROM recherche_fts
                                       WHERE cible_type = 'personne'
                                         AND cible_id IN (1, 2)""").fetchone()
            assert conn.execute("PRAGMA foreign_key_check").fetchall() == []
        finally:
            conn.close()
    print("  OK FTS triggers follow writes with foreign keys")


def main():
    print("Tests schéma hybride v0.14.0")
    print("=" * 50)
    tests = [
        test_init_creates_hybrid_schema,
        test_hybrid_views_and_date_bounds,
        test_views_keep_event_and_union_facts_consistent,
        test_reading_targets_integrity,
        test_suggestions_ia_integrity,
        test_derived_bounds_are_conservative,
        test_migration_help,
        test_migration_dry_run_rolls_back,
        test_migration_backup_preserves_data_and_builds_fts,
        test_fts_only_installs_and_repairs,
        test_migration_rejects_old_version_and_object_conflicts,
        test_fts_triggers_follow_writes,
    ]
    failed = 0
    for test in tests:
        try:
            test()
        except (AssertionError, sqlite3.Error, subprocess.TimeoutExpired) as error:
            print(f"  FAIL {test.__name__}: {error}")
            failed += 1
        except Exception as error:
            print(f"  ERROR {test.__name__}: {error}")
            failed += 1
    print("=" * 50)
    if failed:
        print(f"{failed} test(s) failed")
        return 1
    print(f"All {len(tests)} tests passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
