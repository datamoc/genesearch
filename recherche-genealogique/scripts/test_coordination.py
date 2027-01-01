#!/usr/bin/env python3
"""Offline tests for cooperative multi-agent coordination."""
import json
import os
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

SCRIPTS = Path(__file__).parent
sys.path.insert(0, str(SCRIPTS))

import coordination as coordination_module  # noqa: E402
from coordination import (  # noqa: E402
    REGISTRY_THREAD_LOCK, Coordination, CoordinationError, LockBusy,
    acquire_lock, append_log, backup_sqlite, canonical_json, connect_readonly,
    heartbeat_lock, list_locks, log_hash_state, read_log_events, registry_lock,
    release_lock, repair_log, take_snapshot, verify_log, write_json_atomic,
)


def create_minimal(path):
    conn = sqlite3.connect(str(path))
    conn.executescript("""
        PRAGMA foreign_keys = ON;
        CREATE TABLE items(id INTEGER PRIMARY KEY, name TEXT NOT NULL);
        CREATE TABLE parents(id INTEGER PRIMARY KEY, name TEXT NOT NULL);
        CREATE TABLE children(
          id INTEGER PRIMARY KEY,
          parent_id INTEGER NOT NULL REFERENCES parents(id),
          name TEXT NOT NULL
        );
        INSERT INTO items VALUES(1, 'one'), (2, 'two');
        INSERT INTO parents VALUES(1, 'parent');
    """)
    conn.commit()
    conn.close()


def create_full(path):
    result = subprocess.run(
        [sys.executable, str(SCRIPTS / "init_db.py"), str(path)],
        capture_output=True, text=True, timeout=30)
    if result.returncode:
        raise AssertionError(result.stderr)
    conn = sqlite3.connect(str(path))
    conn.execute("PRAGMA foreign_keys = ON")
    conn.execute("INSERT INTO persons(id, full_name) VALUES(1, 'Test Person')")
    conn.execute("INSERT INTO sources(id, label) VALUES(1, 'Test source')")
    conn.execute("""INSERT INTO readings(id, source_id, transcription, reader)
                    VALUES(1, 1, 'original reading', 'test')""")
    conn.execute("""INSERT INTO claims(id, subject_type, subject_id, proposition)
                    VALUES(1, 'person', 1, 'original claim')""")
    conn.commit()
    conn.close()


def change_work(meta, statements, foreign_keys=True):
    conn = sqlite3.connect(meta["work_path"])
    conn.execute("PRAGMA foreign_keys = " + ("ON" if foreign_keys else "OFF"))
    for statement in statements:
        if isinstance(statement, tuple):
            conn.execute(statement[0], statement[1])
        else:
            conn.execute(statement)
    conn.commit()
    conn.close()


def run_script(script, *args):
    return subprocess.run(
        [sys.executable, str(SCRIPTS / script), "--lang", "fr", *map(str, args)],
        capture_output=True, text=True, timeout=30)


def start_script(script, *args):
    return subprocess.Popen(
        [sys.executable, str(SCRIPTS / script), "--lang", "fr", *map(str, args)],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)


class CoordinationTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.db = Path(self.temporary.name) / "test.db"
        create_minimal(self.db)
        self.coord = Coordination(self.db)

    def canonical_value(self, sql):
        conn = sqlite3.connect(str(self.db))
        try:
            return conn.execute(sql).fetchone()[0]
        finally:
            conn.close()

    def test_disjoint_merges_backup_and_log(self):
        alice = self.coord.checkout("alice")
        bob = self.coord.checkout("bob")
        change_work(alice, [("UPDATE items SET name = ? WHERE id = 1", ("A",))])
        change_work(bob, [("UPDATE items SET name = ? WHERE id = 2", ("B",))])
        self.assertEqual(self.canonical_value("SELECT name FROM items WHERE id = 1"), "one")

        first = self.coord.merge("alice")
        second = self.coord.merge("bob")
        self.assertEqual(first["status"], "merged")
        self.assertEqual(second["status"], "merged")
        self.assertEqual(self.canonical_value("SELECT name FROM items WHERE id = 1"), "A")
        self.assertEqual(self.canonical_value("SELECT name FROM items WHERE id = 2"), "B")
        self.assertTrue(Path(first["backup"]).is_file())
        self.assertTrue(Path(second["backup"]).is_file())
        backup = sqlite3.connect(first["backup"])
        try:
            self.assertEqual(backup.execute("SELECT name FROM items WHERE id = 1").fetchone()[0], "one")
            self.assertEqual(backup.execute("SELECT name FROM items WHERE id = 2").fetchone()[0], "two")
        finally:
            backup.close()
        self.assertEqual(verify_log(self.coord)["events"], 4)
        self.assertEqual(self.coord.status("alice")["checkouts"][0]["status"], "merged")
        event = json.loads(self.coord.log_path.read_text(encoding="utf-8").splitlines()[-1])
        self.assertNotIn("row_value", event["operations"][0])

    def test_dry_run_has_no_side_effects(self):
        meta = self.coord.checkout("alice")
        change_work(meta, ["UPDATE items SET name = 'changed' WHERE id = 1"])
        conn = connect_readonly(self.db)
        try:
            before = take_snapshot(conn)["hash"]
        finally:
            conn.close()
        result = self.coord.merge("alice", dry_run=True)
        self.assertEqual(result["status"], "dry-run")
        self.assertEqual(result["counts"]["update"], 1)
        conn = connect_readonly(self.db)
        try:
            self.assertEqual(take_snapshot(conn)["hash"], before)
        finally:
            conn.close()
        self.assertFalse(self.coord.log_path.exists())
        self.assertEqual(list(self.coord.root.glob("backups/*.bak")), [])
        self.assertEqual(self.coord.status("alice")["checkouts"][0]["status"], "active")

    def test_same_row_conflict_preserves_canonical(self):
        alice = self.coord.checkout("alice")
        bob = self.coord.checkout("bob")
        change_work(alice, ["UPDATE items SET name = 'alice' WHERE id = 1"])
        change_work(bob, ["UPDATE items SET name = 'bob' WHERE id = 1"])
        self.assertEqual(self.coord.merge("alice")["status"], "merged")
        result = self.coord.merge("bob")
        self.assertEqual(result["status"], "conflict")
        self.assertEqual(result["conflicts"][0]["reason"], "concurrent")
        self.assertEqual(self.canonical_value("SELECT name FROM items WHERE id = 1"), "alice")
        self.assertEqual(self.coord.status("bob")["checkouts"][0]["status"], "active")
        self.assertNotIn("backup", result)
        self.assertEqual(verify_log(self.coord)["events"], 3)

    def test_same_insert_id_is_not_remapped(self):
        alice = self.coord.checkout("alice")
        bob = self.coord.checkout("bob")
        change_work(alice, ["INSERT INTO items VALUES(3, 'alice')"])
        change_work(bob, ["INSERT INTO items VALUES(3, 'bob')"])
        self.assertEqual(self.coord.merge("alice")["status"], "merged")
        result = self.coord.merge("bob")
        self.assertEqual(result["status"], "conflict")
        self.assertEqual(self.canonical_value("SELECT name FROM items WHERE id = 3"), "alice")
        self.assertEqual(self.canonical_value("SELECT COUNT(*) FROM items WHERE id = 3"), 1)

    def run_concurrent_merges(self, agents):
        barrier = threading.Barrier(len(agents) + 1)
        results = {}
        errors = {}

        def worker(agent):
            coord = Coordination(self.db)
            barrier.wait()
            try:
                results[agent] = coord.merge(agent)
            except Exception as error:  # surfaced in the main thread
                errors[agent] = error

        threads = [threading.Thread(target=worker, args=(agent,)) for agent in agents]
        for thread in threads:
            thread.start()
        barrier.wait()
        for thread in threads:
            thread.join(40)
            self.assertFalse(thread.is_alive())
        if errors:
            raise errors[next(iter(errors))]
        return results

    def test_concurrent_disjoint_merges_wait_and_succeed(self):
        alice = self.coord.checkout("alice")
        bob = self.coord.checkout("bob")
        change_work(alice, ["UPDATE items SET name = 'A' WHERE id = 1"])
        change_work(bob, ["UPDATE items SET name = 'B' WHERE id = 2"])
        results = self.run_concurrent_merges(["alice", "bob"])
        self.assertEqual({result["status"] for result in results.values()}, {"merged"})
        self.assertEqual(self.canonical_value("SELECT name FROM items WHERE id = 1"), "A")
        self.assertEqual(self.canonical_value("SELECT name FROM items WHERE id = 2"), "B")
        self.assertEqual(verify_log(self.coord)["events"], 4)

    def test_concurrent_same_row_has_one_winner(self):
        alice = self.coord.checkout("alice")
        bob = self.coord.checkout("bob")
        change_work(alice, ["UPDATE items SET name = 'A' WHERE id = 1"])
        change_work(bob, ["UPDATE items SET name = 'B' WHERE id = 1"])
        results = self.run_concurrent_merges(["alice", "bob"])
        self.assertEqual(sorted(result["status"] for result in results.values()),
                         ["conflict", "merged"])
        winner = next(agent for agent, result in results.items()
                      if result["status"] == "merged")
        expected = "A" if winner == "alice" else "B"
        self.assertEqual(self.canonical_value("SELECT name FROM items WHERE id = 1"), expected)

    def test_immutable_readings_and_claims(self):
        full = Path(self.temporary.name) / "full.db"
        create_full(full)
        coord = Coordination(full)
        meta = coord.checkout("alice")
        change_work(meta, [
            "UPDATE readings SET transcription = 'altered' WHERE id = 1",
            "UPDATE claims SET proposition = 'altered' WHERE id = 1",
        ])
        result = coord.merge("alice")
        self.assertEqual(result["status"], "conflict")
        self.assertEqual({conflict["reason"] for conflict in result["conflicts"]},
                         {"immutable"})
        conn = sqlite3.connect(str(full))
        try:
            self.assertEqual(conn.execute("SELECT transcription FROM readings WHERE id = 1").fetchone()[0],
                             "original reading")
            self.assertEqual(conn.execute("SELECT proposition FROM claims WHERE id = 1").fetchone()[0],
                             "original claim")
        finally:
            conn.close()

        change_work(meta, [
            "UPDATE readings SET transcription = 'original reading' WHERE id = 1",
            "UPDATE claims SET proposition = 'original claim' WHERE id = 1",
            "INSERT INTO readings(id, source_id, transcription, supersedes) VALUES(2, 1, 'correction', 1)",
            "INSERT INTO claims(id, subject_type, subject_id, proposition, supersedes) VALUES(2, 'person', 1, 'correction', 1)",
        ])
        merged = coord.merge("alice")
        self.assertEqual(merged["status"], "merged")
        self.assertEqual(merged["counts"]["insert"], 2)
        bob = coord.checkout("bob")
        change_work(bob, ["DELETE FROM claims WHERE id = 2"])
        deleted = coord.merge("bob")
        self.assertEqual(deleted["status"], "conflict")
        self.assertEqual(deleted["conflicts"][0]["reason"], "immutable")
        conn = sqlite3.connect(str(full))
        try:
            self.assertEqual(conn.execute("SELECT proposition FROM claims WHERE id = 2").fetchone()[0],
                             "correction")
            self.assertTrue(conn.execute(
                "SELECT 1 FROM recherche_fts WHERE recherche_fts MATCH 'correction'").fetchone())
        finally:
            conn.close()

    def test_schema_change_and_base_tamper_are_rejected(self):
        meta = self.coord.checkout("alice")
        change_work(meta, ["ALTER TABLE items ADD COLUMN extra TEXT"])
        with self.assertRaises(CoordinationError) as caught:
            self.coord.merge("alice")
        self.assertEqual(caught.exception.key, "agents.schema_changed")

        bob = self.coord.checkout("bob")
        base = sqlite3.connect(bob["base_path"])
        base.execute("UPDATE items SET name = 'tampered' WHERE id = 1")
        base.commit()
        base.close()
        with self.assertRaises(CoordinationError) as caught:
            self.coord.merge("bob")
        self.assertEqual(caught.exception.key, "agents.base_changed")

    def test_foreign_key_violation_rolls_back(self):
        meta = self.coord.checkout("alice")
        change_work(meta, ["INSERT INTO children VALUES(1, 999, 'orphan')"],
                    foreign_keys=False)
        with self.assertRaises(CoordinationError) as caught:
            self.coord.merge("alice")
        self.assertEqual(caught.exception.key, "agents.fk_violation")
        self.assertEqual(self.canonical_value("SELECT COUNT(*) FROM children"), 0)
        self.assertEqual(len(list(self.coord.root.glob("backups/*.bak"))), 1)
        self.assertEqual(self.coord.status("alice")["checkouts"][0]["status"], "active")
        self.assertFalse(any(lock["resource"] == "@merge" for lock in list_locks(self.coord)))

    def test_post_commit_error_recovers_merged(self):
        meta = self.coord.checkout("alice")
        change_work(meta, ["UPDATE items SET name = 'committed' WHERE id = 1"])

        def fail_merged(coord, event):
            if event.get("status") == "merged":
                raise OSError("simulated post-commit failure")
            return append_log(coord, event)

        with mock.patch("coordination.append_log", side_effect=fail_merged):
            with self.assertRaises(OSError):
                self.coord.merge("alice")
        self.assertEqual(self.coord.status("alice")["checkouts"][0]["status"],
                         "uncertain")
        self.assertEqual(self.canonical_value("SELECT name FROM items WHERE id = 1"),
                         "committed")
        with self.assertRaises(CoordinationError) as caught:
            self.coord.merge("alice")
        self.assertEqual(caught.exception.key, "agents.checkout_inactive")
        recovered = self.coord.recover("alice", meta["checkout_id"])
        self.assertEqual(recovered["resolution"], "merged")
        self.assertEqual(self.coord.status("alice")["checkouts"][0]["status"],
                         "merged")
        self.assertEqual(verify_log(self.coord)["events"], 2)

    def test_table_without_key_modified_is_rejected(self):
        conn = sqlite3.connect(str(self.db))
        conn.execute("CREATE TABLE logs(value TEXT)")
        conn.commit()
        conn.close()
        meta = self.coord.checkout("alice")
        change_work(meta, ["INSERT INTO logs VALUES('new')"])
        with self.assertRaises(CoordinationError) as caught:
            self.coord.merge("alice")
        self.assertEqual(caught.exception.key, "agents.key_required")
        self.assertEqual(self.canonical_value("SELECT COUNT(*) FROM logs"), 0)

    def test_unique_collision_rolls_back(self):
        conn = sqlite3.connect(str(self.db))
        conn.execute("""CREATE TABLE unique_links(
                          id INTEGER PRIMARY KEY, a INTEGER, b INTEGER,
                          UNIQUE(a, b))""")
        conn.commit()
        conn.close()
        alice = self.coord.checkout("alice")
        bob = self.coord.checkout("bob")
        change_work(alice, ["INSERT INTO unique_links VALUES(1, 1, 1)"])
        change_work(bob, ["INSERT INTO unique_links VALUES(2, 1, 1)"])
        self.assertEqual(self.coord.merge("alice")["status"], "merged")
        with self.assertRaises(sqlite3.IntegrityError):
            self.coord.merge("bob")
        self.assertEqual(self.canonical_value("SELECT COUNT(*) FROM unique_links"), 1)
        self.assertEqual(self.coord.status("bob")["checkouts"][0]["status"], "active")
        self.assertFalse(any(lock["resource"] == "@merge" for lock in list_locks(self.coord)))

    def test_lock_heartbeat_expiry_and_validation(self):
        acquired = acquire_lock(self.coord, "alice", "question:1", ttl=1)
        self.assertEqual(acquired["agent"], "alice")
        with self.assertRaises(LockBusy):
            acquire_lock(self.coord, "bob", "question:1", ttl=1)
        renewed = heartbeat_lock(self.coord, "alice", "question:1", ttl=2)
        self.assertEqual(renewed["ttl"], 2)
        with self.assertRaises(CoordinationError) as caught:
            release_lock(self.coord, "bob", "question:1")
        self.assertEqual(caught.exception.key, "agents.lock_owner")
        self.assertFalse(list_locks(self.coord)[0]["stale"])
        self.assertTrue(release_lock(self.coord, "alice", "question:1")["released"])
        self.assertFalse(release_lock(self.coord, "alice", "question:1")["released"])

        acquire_lock(self.coord, "alice", "site:example.org", ttl=1)
        time.sleep(1.1)
        recovered = acquire_lock(self.coord, "bob", "site:example.org", ttl=30)
        self.assertTrue(recovered["recovered"])
        self.assertEqual(recovered["agent"], "bob")
        release_lock(self.coord, "bob", "site:example.org")
        with self.assertRaises(CoordinationError) as caught:
            acquire_lock(self.coord, "../alice", "question:1")
        self.assertEqual(caught.exception.key, "agents.bad_agent")
        with self.assertRaises(CoordinationError) as caught:
            acquire_lock(self.coord, "alice", "../secret")
        self.assertEqual(caught.exception.key, "agents.bad_resource")
        with self.assertRaises(CoordinationError) as caught:
            acquire_lock(self.coord, "alice", "question:1", ttl=0)
        self.assertEqual(caught.exception.key, "agents.bad_ttl")

    def test_lock_atomic_competition(self):
        agents = ["a" + str(index) for index in range(8)]
        barrier = threading.Barrier(len(agents) + 1)
        winners = []
        busy = []

        def worker(agent):
            coord = Coordination(self.db)
            barrier.wait()
            try:
                acquire_lock(coord, agent, "browser:chrome-test", ttl=30)
                winners.append(agent)
            except LockBusy:
                busy.append(agent)

        threads = [threading.Thread(target=worker, args=(agent,)) for agent in agents]
        for thread in threads:
            thread.start()
        barrier.wait()
        for thread in threads:
            thread.join(20)
            self.assertFalse(thread.is_alive())
        self.assertEqual(len(winners), 1)
        self.assertEqual(len(busy), len(agents) - 1)
        release_lock(self.coord, winners[0], "browser:chrome-test")

    def test_windows_sharing_violation_is_retried(self):
        acquire_lock(self.coord, "alice", "question:9", ttl=30)
        original_unlink = Path.unlink
        attempts = []

        def flaky_unlink(path, *args, **kwargs):
            if path.name == "owner.json" and not attempts:
                attempts.append(1)
                raise PermissionError(32, "simulated WinError 32")
            return original_unlink(path, *args, **kwargs)

        with mock.patch.object(Path, "unlink", flaky_unlink):
            result = release_lock(self.coord, "alice", "question:9")
        self.assertTrue(result["released"])
        self.assertEqual(len(attempts), 1)

    def test_log_tamper_is_detected(self):
        meta = self.coord.checkout("alice")
        change_work(meta, ["UPDATE items SET name = 'changed' WHERE id = 1"])
        self.coord.merge("alice")
        self.assertEqual(verify_log(self.coord)["events"], 2)
        lines = self.coord.log_path.read_text(encoding="utf-8").splitlines()
        event = json.loads(lines[-1])
        event["status"] = "tampered"
        lines[-1] = canonical_json(event)
        self.coord.log_path.write_text("\n".join(lines) + "\n", encoding="utf-8")
        with self.assertRaises(CoordinationError) as caught:
            verify_log(self.coord)
        self.assertEqual(caught.exception.key, "agents.log_invalid")
        self.assertFalse(any(lock["resource"] == "@merge" for lock in list_locks(self.coord)))

    def test_abandon_and_multiple_checkout_selection(self):
        first = self.coord.checkout("alice")
        second = self.coord.checkout("alice")
        with self.assertRaises(CoordinationError) as caught:
            self.coord.merge("alice")
        self.assertEqual(caught.exception.key, "agents.checkout_required")
        self.assertEqual(len(self.coord.status("alice")["checkouts"]), 2)
        abandoned = self.coord.abandon("alice", first["checkout_id"])
        self.assertEqual(abandoned["status"], "abandoned")
        self.assertTrue(Path(abandoned["work_path"]).is_file())
        with self.assertRaises(CoordinationError) as caught:
            self.coord.merge("alice", first["checkout_id"])
        self.assertEqual(caught.exception.key, "agents.checkout_inactive")
        merged = self.coord.merge("alice", second["checkout_id"])
        self.assertEqual(merged["status"], "merged")
        self.assertEqual(verify_log(self.coord)["events"], 3)

    def test_orphan_lock_recovers_after_grace(self):
        acquire_lock(self.coord, "alice", "question:77", ttl=30)
        path = next((self.coord.root / "locks").glob("*.lock"))
        (path / "owner.json").unlink()
        with self.assertRaises(LockBusy):
            acquire_lock(self.coord, "bob", "question:77", ttl=30)
        orphan = list_locks(self.coord)[0]
        self.assertTrue(orphan["orphan"])
        self.assertFalse(orphan["stale"])
        old = time.time() - 61
        os.utime(path, (old, old))
        self.assertTrue(list_locks(self.coord)[0]["stale"])
        recovered = acquire_lock(self.coord, "bob", "question:77", ttl=30)
        self.assertTrue(recovered["recovered"])
        release_lock(self.coord, "bob", "question:77")

    def test_abandoned_checkout_is_not_resurrected(self):
        meta = self.coord.checkout("alice")
        abandoned = dict(meta, status="abandoned")
        self.coord.save_meta(abandoned)
        active = dict(meta, status="active")
        calls = []

        def select_once(coord, agent, checkout_id=None, active_only=True):
            calls.append(1)
            if len(calls) == 1:
                return active
            raise CoordinationError("agents.checkout_inactive",
                                    checkout=checkout_id)

        with mock.patch.object(Coordination, "select_checkout", select_once), \
                mock.patch.object(Coordination, "save_meta") as save_meta:
            with self.assertRaises(CoordinationError):
                self.coord.merge("alice", meta["checkout_id"])
            save_meta.assert_not_called()
        current = self.coord.status("alice", meta["checkout_id"])
        self.assertEqual(current["checkouts"][0]["status"], "abandoned")

    def test_checkout_id_traversal_is_rejected(self):
        with self.assertRaises(CoordinationError) as caught:
            self.coord.status("alice", "../../..")
        self.assertEqual(caught.exception.key, "agents.bad_checkout")
        meta = self.coord.checkout("alice")
        meta["checkout_id"] = "../outside"
        with self.assertRaises(CoordinationError) as caught:
            self.coord.save_meta(meta)
        self.assertEqual(caught.exception.key, "agents.bad_checkout")

    def test_remote_immutable_change_is_reported(self):
        full = Path(self.temporary.name) / "remote-immutable.db"
        create_full(full)
        coord = Coordination(full)
        coord.checkout("alice")
        conn = sqlite3.connect(str(full))
        conn.execute("UPDATE readings SET transcription = 'external' WHERE id = 1")
        conn.commit()
        conn.close()
        result = coord.merge("alice")
        self.assertEqual(result["status"], "conflict")
        self.assertEqual(result["conflicts"][0]["reason"], "immutable_remote")

    def test_storage_class_change_is_detected(self):
        conn = sqlite3.connect(str(self.db))
        conn.execute("CREATE TABLE values_table(id INTEGER PRIMARY KEY, value)")
        conn.execute("INSERT INTO values_table VALUES(1, 1)")
        conn.commit()
        conn.close()
        meta = self.coord.checkout("alice")
        change_work(meta, ["UPDATE values_table SET value = 1.0 WHERE id = 1"])
        result = self.coord.merge("alice")
        self.assertEqual(result["counts"]["update"], 1)
        self.assertEqual(self.canonical_value(
            "SELECT typeof(value) FROM values_table WHERE id = 1"), "real")

    def test_work_change_during_merge_rolls_back(self):
        meta = self.coord.checkout("alice")
        change_work(meta, ["UPDATE items SET name = 'local' WHERE id = 1"])
        real_apply = coordination_module.apply_plan

        def change_during(conn, remote, plan, heartbeat=None):
            result = real_apply(conn, remote, plan, heartbeat=heartbeat)
            work = sqlite3.connect(meta["work_path"])
            work.execute("UPDATE items SET name = 'concurrent' WHERE id = 2")
            work.commit()
            work.close()
            return result

        with mock.patch("coordination.apply_plan", side_effect=change_during):
            with self.assertRaises(CoordinationError) as caught:
                self.coord.merge("alice")
        self.assertEqual(caught.exception.key, "agents.work_changed")
        self.assertEqual(self.canonical_value("SELECT name FROM items WHERE id = 1"), "one")
        self.assertEqual(self.canonical_value("SELECT name FROM items WHERE id = 2"), "two")
        self.assertEqual(self.coord.status("alice")["checkouts"][0]["status"], "active")
        self.assertEqual(verify_log(self.coord)["events"], 2)

    def test_truncated_log_blocks_verify_and_append_cleanly(self):
        meta = self.coord.checkout("alice")
        change_work(meta, ["UPDATE items SET name = 'changed' WHERE id = 1"])
        self.coord.merge("alice")
        with self.coord.log_path.open("a", encoding="utf-8") as stream:
            stream.write('{"status":')
        with self.assertRaises(CoordinationError) as caught:
            verify_log(self.coord)
        self.assertEqual(caught.exception.key, "agents.log_invalid")
        with self.assertRaises(CoordinationError) as caught:
            append_log(self.coord, {"status": "merged", "merge_id": "x"})
        self.assertEqual(caught.exception.key, "agents.log_invalid")

    def test_crash_before_commit_recovers_reset_and_retry(self):
        meta = self.coord.checkout("alice")
        change_work(meta, ["UPDATE items SET name = 'retry' WHERE id = 1"])
        script = f"""
import os, sys
sys.path.insert(0, {str(SCRIPTS)!r})
import coordination as c
coord = c.Coordination({str(self.db)!r})
def crash(*args, **kwargs):
    os._exit(18)
c.apply_plan = crash
coord.merge('alice')
"""
        crashed = subprocess.run([sys.executable, "-c", script],
                                 capture_output=True, text=True, timeout=30)
        self.assertEqual(crashed.returncode, 18, crashed.stderr)
        self.assertEqual(self.coord.status("alice")["checkouts"][0]["status"],
                         "merging")
        self.assertEqual(self.canonical_value("SELECT name FROM items WHERE id = 1"), "one")
        recovered = self.coord.recover("alice", meta["checkout_id"])
        self.assertEqual(recovered["resolution"], "reset")
        self.assertEqual(self.coord.status("alice")["checkouts"][0]["status"], "active")
        retried = self.coord.merge("alice")
        self.assertEqual(retried["status"], "merged")
        self.assertEqual(self.canonical_value("SELECT name FROM items WHERE id = 1"), "retry")
        self.assertEqual(verify_log(self.coord)["events"], 4)

    def test_real_process_crash_after_commit_recovers_merge(self):
        meta = self.coord.checkout("alice")
        change_work(meta, ["UPDATE items SET name = 'committed' WHERE id = 1"])
        script = f"""
import os, sys
sys.path.insert(0, {str(SCRIPTS)!r})
import coordination as c
coord = c.Coordination({str(self.db)!r})
real_append = c.append_log
def crash(coord, event):
    if event.get('status') == 'merged':
        os._exit(17)
    return real_append(coord, event)
c.append_log = crash
coord.merge('alice')
"""
        crashed = subprocess.run([sys.executable, "-c", script],
                                 capture_output=True, text=True, timeout=30)
        self.assertEqual(crashed.returncode, 17, crashed.stderr)
        self.assertEqual(self.coord.status("alice")["checkouts"][0]["status"],
                         "merging")
        self.assertEqual(self.canonical_value("SELECT name FROM items WHERE id = 1"),
                         "committed")
        recovered = self.coord.recover("alice", meta["checkout_id"])
        self.assertEqual(recovered["resolution"], "merged")
        self.assertEqual(self.coord.status("alice")["checkouts"][0]["status"],
                         "merged")
        self.assertEqual(verify_log(self.coord)["events"], 2)

    def test_interprocess_lock_competition(self):
        agents = ["p" + str(index) for index in range(6)]
        processes = [(agent, start_script(
            "agents.py", self.db, "lock", "acquire", agent,
            "site:example.org", "--json")) for agent in agents]
        results = []
        for agent, process in processes:
            stdout, stderr = process.communicate(timeout=30)
            results.append((agent, process.returncode, stdout, stderr))
        winners = [result for result in results if result[1] == 0]
        # A fast winner may exit before a sibling checks its PID, so a sibling
        # can legitimately recover the now-orphaned lock. Exactly one process
        # may acquire the lock without recovery; any other exit-0 must report
        # recovered=True.
        fresh_winners = [
            result for result in winners
            if not json.loads(result[2]).get("recovered")
        ]
        self.assertEqual(len(fresh_winners), 1, results)
        for _agent, code, stdout, _stderr in results:
            payload = json.loads(stdout)
            if code:
                self.assertEqual(payload["code"], "agents.lock_busy")
            elif not payload.get("recovered"):
                self.assertEqual(_agent, fresh_winners[0][0])
        release_lock(self.coord, winners[-1][0], "site:example.org")

    def test_interprocess_disjoint_merges(self):
        alice = self.coord.checkout("alice")
        bob = self.coord.checkout("bob")
        change_work(alice, ["UPDATE items SET name = 'A' WHERE id = 1"])
        change_work(bob, ["UPDATE items SET name = 'B' WHERE id = 2"])
        processes = [start_script("agents.py", self.db, "merge", agent, "--json")
                     for agent in ("alice", "bob")]
        results = []
        for process in processes:
            stdout, stderr = process.communicate(timeout=60)
            results.append((process.returncode, stdout, stderr))
        self.assertEqual([result[0] for result in results], [0, 0], results)
        self.assertEqual(self.canonical_value("SELECT name FROM items WHERE id = 1"), "A")
        self.assertEqual(self.canonical_value("SELECT name FROM items WHERE id = 2"), "B")
        self.assertEqual(verify_log(self.coord)["events"], 4)

    def test_interprocess_same_row_conflict_exit_code(self):
        alice = self.coord.checkout("alice")
        bob = self.coord.checkout("bob")
        change_work(alice, ["UPDATE items SET name = 'A' WHERE id = 1"])
        change_work(bob, ["UPDATE items SET name = 'B' WHERE id = 1"])
        processes = [start_script("agents.py", self.db, "merge", agent, "--json")
                     for agent in ("alice", "bob")]
        codes = []
        for process in processes:
            stdout, stderr = process.communicate(timeout=60)
            codes.append(process.returncode)
        self.assertEqual(sorted(codes), [0, 3], codes)

    def test_heartbeat_prevents_stale_takeover(self):
        acquire_lock(self.coord, "alice", "question:55", ttl=1)
        script = f"""
import sys, time
sys.path.insert(0, {str(SCRIPTS)!r})
from coordination import Coordination, heartbeat_lock
coord = Coordination({str(self.db)!r})
for index in range(8):
    heartbeat_lock(coord, 'alice', 'question:55', ttl=2)
    if index == 0:
        print('ready', flush=True)
    time.sleep(0.25)
"""
        process = subprocess.Popen([sys.executable, "-c", script],
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                   text=True)
        self.assertEqual(process.stdout.readline().strip(), "ready")
        with self.assertRaises(LockBusy):
            acquire_lock(self.coord, "bob", "question:55", ttl=1)
        _stdout, stderr = process.communicate(timeout=15)
        self.assertEqual(process.returncode, 0, stderr)
        time.sleep(2.1)
        recovered = acquire_lock(self.coord, "bob", "question:55", ttl=30)
        self.assertTrue(recovered["recovered"])
        release_lock(self.coord, "bob", "question:55")

    def test_atomic_replace_retries_windows_sharing(self):
        target = self.coord.root / "replace-test.json"
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text("old", encoding="utf-8")
        real_replace = os.replace
        attempts = []

        def flaky_replace(source, destination):
            if destination == str(target) and not attempts:
                attempts.append(1)
                raise PermissionError(32, "simulated WinError 32")
            return real_replace(source, destination)

        with mock.patch("coordination.os.replace", side_effect=flaky_replace):
            write_json_atomic(target, {"new": True})
        self.assertEqual(len(attempts), 1)
        self.assertEqual(json.loads(target.read_text(encoding="utf-8")), {"new": True})

    def test_prepared_and_merged_have_distinct_event_ids(self):
        meta = self.coord.checkout("alice")
        change_work(meta, ["UPDATE items SET name = 'changed' WHERE id = 1"])
        result = self.coord.merge("alice")
        events = [json.loads(line) for line in
                  self.coord.log_path.read_text(encoding="utf-8").splitlines()]
        self.assertEqual([event["status"] for event in events],
                         ["prepared", "merged"])
        self.assertEqual(events[0]["merge_id"], events[1]["merge_id"])
        self.assertNotEqual(events[0]["event_id"], events[1]["event_id"])
        self.assertEqual(result["event_id"], events[1]["event_id"])

    def test_snapshot_and_backup_heartbeat(self):
        calls = []
        destination = Path(self.temporary.name) / "heartbeat-backup.db"
        backup_sqlite(self.db, destination, heartbeat=lambda: calls.append(1))
        self.assertGreaterEqual(len(calls), 2)
        snapshot_calls = []
        conn = connect_readonly(self.db)
        try:
            take_snapshot(conn, start_transaction=True,
                          heartbeat=lambda: snapshot_calls.append(1))
        finally:
            conn.close()
        self.assertGreaterEqual(len(snapshot_calls), 2)

    def test_key_storage_class_change_is_delete_and_insert(self):
        conn = sqlite3.connect(str(self.db))
        conn.execute("CREATE TABLE key_table(k NOT NULL, value, UNIQUE(k))")
        conn.execute("INSERT INTO key_table VALUES(1, 'integer')")
        conn.commit()
        conn.close()
        meta = self.coord.checkout("alice")
        change_work(meta, ["UPDATE key_table SET k = 1.0, value = 'real'"])
        result = self.coord.merge("alice")
        self.assertEqual(result["status"], "merged")
        self.assertEqual(result["counts"]["delete"], 1)
        self.assertEqual(result["counts"]["insert"], 1)
        self.assertEqual({operation["action"] for operation in result["operations"]},
                         {"delete", "insert"})
        self.assertEqual(self.canonical_value("SELECT typeof(k) FROM key_table"), "real")
        self.assertEqual(self.canonical_value("SELECT value FROM key_table"), "real")

    def test_trailing_log_repair_requires_acceptance_and_preserves_backup(self):
        meta = self.coord.checkout("alice")
        change_work(meta, ["UPDATE items SET name = 'changed' WHERE id = 1"])
        self.coord.merge("alice")
        valid = self.coord.log_path.read_bytes()
        corrupted = valid + b'{"status":'
        self.coord.log_path.write_bytes(corrupted)
        with self.assertRaises(CoordinationError) as caught:
            repair_log(self.coord)
        self.assertEqual(caught.exception.key, "agents.repair_accept_required")
        self.assertEqual(self.coord.log_path.read_bytes(), corrupted)
        result = repair_log(self.coord, accepted=True)
        self.assertEqual(result["status"], "repaired")
        self.assertEqual(result["events"], 3)
        self.assertGreater(result["removed_bytes"], 0)
        self.assertEqual(Path(result["backup"]).read_bytes(), corrupted)
        self.assertEqual(verify_log(self.coord)["events"], 3)
        events = read_log_events(self.coord)
        self.assertEqual(events[-1]["status"], "repair")
        self.assertEqual(events[-1]["backup"], result["backup"])
        bob = self.coord.checkout("bob")
        change_work(bob, ["UPDATE items SET name = 'after-repair' WHERE id = 2"])
        self.assertEqual(self.coord.merge("bob")["status"], "merged")
        self.assertEqual(verify_log(self.coord)["events"], 5)

    def test_log_repair_refuses_middle_corruption(self):
        for index in range(3):
            append_log(self.coord, {"status": "note", "index": index})
        lines = self.coord.log_path.read_bytes().splitlines(keepends=True)
        event = json.loads(lines[0])
        event["status"] = "tampered"
        lines[0] = (canonical_json(event) + "\n").encode("utf-8")
        corrupted = b"".join(lines)
        self.coord.log_path.write_bytes(corrupted)
        backup = Path(self.temporary.name) / "middle-backup.bak"
        with self.assertRaises(CoordinationError) as caught:
            repair_log(self.coord, accepted=True, backup_path=backup)
        self.assertEqual(caught.exception.key, "agents.log_repair_refused")
        self.assertEqual(self.coord.log_path.read_bytes(), corrupted)
        self.assertFalse(backup.exists())

    def test_append_after_valid_log_without_final_newline(self):
        append_log(self.coord, {"status": "note", "index": 1})
        self.coord.log_path.write_bytes(self.coord.log_path.read_bytes().rstrip(b"\n"))
        append_log(self.coord, {"status": "note", "index": 2})
        self.assertEqual(verify_log(self.coord)["events"], 2)
        self.assertEqual(len(self.coord.log_path.read_bytes().splitlines()), 2)

    def test_repair_log_cli(self):
        append_log(self.coord, {"status": "note"})
        with self.coord.log_path.open("ab") as stream:
            stream.write(b"\xff")
        refused = run_script("agents.py", self.db, "repair-log", "--json")
        self.assertEqual(refused.returncode, 1, refused.stderr)
        self.assertEqual(json.loads(refused.stdout)["code"],
                         "agents.repair_accept_required")
        repaired = run_script("agents.py", self.db, "repair-log",
                              "--accepter-reparation", "--json")
        self.assertEqual(repaired.returncode, 0, repaired.stderr)
        self.assertEqual(json.loads(repaired.stdout)["status"], "repaired")
        verified = run_script("agents.py", self.db, "verify-log", "--json")
        self.assertEqual(verified.returncode, 0, verified.stderr)
        self.assertEqual(json.loads(verified.stdout)["events"], 2)

    def test_uncertain_abandon_requires_recovery_then_force(self):
        for status in ("merging", "uncertain"):
            with self.subTest(status=status):
                agent = "alice" + status
                meta = self.coord.checkout(agent)
                self.coord.save_meta(dict(meta, status=status))
                with self.assertRaises(CoordinationError) as caught:
                    self.coord.abandon(agent, meta["checkout_id"], force=True)
                self.assertEqual(caught.exception.key, "agents.recover_first")
                with self.assertRaises(CoordinationError) as caught:
                    self.coord.recover(agent, meta["checkout_id"])
                self.assertEqual(caught.exception.key, "agents.recovery_required")
                current = self.coord.status(agent, meta["checkout_id"])["checkouts"][0]
                self.assertTrue(current["recovery_attempted"])
                abandoned = self.coord.abandon(agent, meta["checkout_id"], force=True)
                self.assertEqual(abandoned["status"], "abandoned")

    def test_recover_merged_allows_later_legitimate_merge(self):
        alice = self.coord.checkout("alice")
        bob = self.coord.checkout("bob")
        change_work(alice, ["UPDATE items SET name = 'A' WHERE id = 1"])
        change_work(bob, ["UPDATE items SET name = 'B' WHERE id = 2"])

        def fail_after_merged(coord, event):
            written = append_log(coord, event)
            if event.get("status") == "merged":
                raise OSError("simulated failure after merged append")
            return written

        with mock.patch("coordination.append_log", side_effect=fail_after_merged):
            with self.assertRaises(OSError):
                self.coord.merge("alice")
        self.assertEqual(self.coord.merge("bob")["status"], "merged")
        recovered = self.coord.recover("alice", alice["checkout_id"])
        self.assertEqual(recovered["resolution"], "merged")
        events = read_log_events(self.coord)
        valid, expected = log_hash_state(events)
        self.assertTrue(valid)
        self.assertEqual(recovered["current_hash"], expected)

    def test_recover_merged_rejects_external_hash_change(self):
        meta = self.coord.checkout("alice")
        change_work(meta, ["UPDATE items SET name = 'committed' WHERE id = 1"])

        def fail_after_merged(coord, event):
            written = append_log(coord, event)
            if event.get("status") == "merged":
                raise OSError("simulated failure after merged append")
            return written

        with mock.patch("coordination.append_log", side_effect=fail_after_merged):
            with self.assertRaises(OSError):
                self.coord.merge("alice")
        conn = sqlite3.connect(str(self.db))
        conn.execute("UPDATE items SET name = 'external' WHERE id = 2")
        conn.commit()
        conn.close()
        with self.assertRaises(CoordinationError) as caught:
            self.coord.recover("alice", meta["checkout_id"])
        self.assertEqual(caught.exception.key, "agents.recovery_required")
        current = self.coord.status("alice", meta["checkout_id"])["checkouts"][0]
        self.assertTrue(current["recovery_attempted"])

    def test_real_process_crash_after_expected_hash_before_commit(self):
        meta = self.coord.checkout("alice")
        change_work(meta, ["UPDATE items SET name = 'retry' WHERE id = 1"])
        script = f"""
import os, sys
sys.path.insert(0, {str(SCRIPTS)!r})
import coordination as c
coord = c.Coordination({str(self.db)!r})
real_save = c.Coordination.save_meta
def crash(self, meta):
    real_save(self, meta)
    if meta.get('expected_after_hash'):
        os._exit(19)
c.Coordination.save_meta = crash
coord.merge('alice')
"""
        crashed = subprocess.run([sys.executable, "-c", script],
                                 capture_output=True, text=True, timeout=30)
        self.assertEqual(crashed.returncode, 19, crashed.stderr)
        current = self.coord.status("alice", meta["checkout_id"])["checkouts"][0]
        self.assertEqual(current["status"], "merging")
        self.assertTrue(current["expected_after_hash"])
        self.assertEqual(self.canonical_value("SELECT name FROM items WHERE id = 1"), "one")
        recovered = self.coord.recover("alice", meta["checkout_id"])
        self.assertEqual(recovered["resolution"], "reset")
        self.assertEqual(self.coord.merge("alice")["status"], "merged")
        self.assertEqual(self.canonical_value("SELECT name FROM items WHERE id = 1"), "retry")

    def test_registry_thread_lock_times_out(self):
        self.assertTrue(REGISTRY_THREAD_LOCK.acquire())
        errors = []

        def contender():
            try:
                with registry_lock(self.coord, timeout=0.05):
                    pass
            except CoordinationError as error:
                errors.append(error.key)

        thread = threading.Thread(target=contender)
        thread.start()
        thread.join(2)
        self.assertFalse(thread.is_alive())
        REGISTRY_THREAD_LOCK.release()
        self.assertEqual(errors, ["agents.registry_busy"])

    def test_successful_recovery_clears_recovery_attempted(self):
        meta = self.coord.checkout("alice")
        conn = connect_readonly(self.db)
        try:
            before = take_snapshot(conn)["hash"]
        finally:
            conn.close()
        stored = self.coord.load_meta("alice", meta["checkout_id"])
        stored.update(status="merging", merge_id="a" * 32,
                      before_hash=before, recovery_attempted=True)
        self.coord.save_meta(stored)
        recovered = self.coord.recover("alice", meta["checkout_id"])
        self.assertEqual(recovered["resolution"], "reset")
        current = self.coord.status("alice", meta["checkout_id"])["checkouts"][0]
        self.assertEqual(current["status"], "active")
        self.assertNotIn("recovery_attempted", current)
        stored = self.coord.load_meta("alice", meta["checkout_id"])
        stored.update(status="merging", merge_id="b" * 32)
        self.coord.save_meta(stored)
        with self.assertRaises(CoordinationError) as caught:
            self.coord.abandon("alice", meta["checkout_id"], force=True)
        self.assertEqual(caught.exception.key, "agents.recover_first")

    def test_orphan_prepared_does_not_poison_later_merged_recovery(self):
        alice = self.coord.checkout("alice")
        bob = self.coord.checkout("bob")
        change_work(alice, ["UPDATE items SET name = 'A' WHERE id = 1"])
        change_work(bob, ["UPDATE items SET name = 'B' WHERE id = 2"])
        script = f"""
import os, sys
sys.path.insert(0, {str(SCRIPTS)!r})
import coordination as c
coord = c.Coordination({str(self.db)!r})
real_append = c.append_log
def crash(coord, event):
    if event.get('status') == 'merged':
        os._exit(17)
    return real_append(coord, event)
c.append_log = crash
coord.merge('alice', {alice['checkout_id']!r})
"""
        crashed = subprocess.run([sys.executable, "-c", script],
                                 capture_output=True, text=True, timeout=30)
        self.assertEqual(crashed.returncode, 17, crashed.stderr)

        def fail_after_merged(coord, event):
            written = append_log(coord, event)
            if event.get("status") == "merged":
                raise OSError("simulated failure after merged append")
            return written

        with mock.patch("coordination.append_log", side_effect=fail_after_merged):
            with self.assertRaises(OSError):
                self.coord.merge("bob", bob["checkout_id"])
        events = read_log_events(self.coord)
        self.assertEqual([event["status"] for event in events],
                         ["prepared", "prepared", "merged"])
        valid, expected = log_hash_state(events)
        self.assertTrue(valid)
        recovered = self.coord.recover("bob", bob["checkout_id"])
        self.assertEqual(recovered["resolution"], "merged")
        self.assertEqual(recovered["current_hash"], expected)
        trailing = dict(events[-1], status="prepared", merge_id="orphan",
                        event_id="orphan", after_hash=None)
        self.assertFalse(log_hash_state(events + [trailing])[0])

    def test_interleaved_recovery_events_clear_only_matching_pending(self):
        events = [
            {"status": "prepared", "merge_id": "A", "event_id": "A1",
             "before_hash": "H0"},
            {"status": "prepared", "merge_id": "B", "event_id": "B1",
             "before_hash": "H1"},
            {"status": "merged", "merge_id": "A", "event_id": "A2",
             "before_hash": "H0", "after_hash": "H1"},
            {"status": "aborted", "merge_id": "B", "event_id": "B2",
             "before_hash": "H1"},
        ]
        self.assertEqual(log_hash_state(events), (True, "H1"))
        # A merged for A must not clear the newer, still unresolved B.
        self.assertFalse(log_hash_state(events[:-1])[0])
        later = events + [
            {"status": "prepared", "merge_id": "C", "event_id": "C1",
             "before_hash": "H1"},
            {"status": "merged", "merge_id": "C", "event_id": "C2",
             "before_hash": "H1", "after_hash": "H2"},
        ]
        self.assertEqual(log_hash_state(later), (True, "H2"))

    def test_abandon_crash_cannot_resurrect_checkout(self):
        meta = self.coord.checkout("alice")
        change_work(meta, ["UPDATE items SET name = 'not-merged' WHERE id = 1"])
        script = f"""
import os, sys
sys.path.insert(0, {str(SCRIPTS)!r})
import coordination as c
coord = c.Coordination({str(self.db)!r})
def crash(coord, event):
    if event.get('status') == 'abandoned':
        os._exit(20)
    return c.append_log(coord, event)
c.append_log = crash
coord.abandon('alice', {meta['checkout_id']!r})
"""
        crashed = subprocess.run([sys.executable, "-c", script],
                                 capture_output=True, text=True, timeout=30)
        self.assertEqual(crashed.returncode, 20, crashed.stderr)
        current = self.coord.status("alice", meta["checkout_id"])["checkouts"][0]
        self.assertEqual(current["status"], "abandoned")
        with self.assertRaises(CoordinationError) as caught:
            self.coord.merge("alice", meta["checkout_id"])
        self.assertEqual(caught.exception.key, "agents.checkout_inactive")
        self.assertEqual(self.canonical_value("SELECT name FROM items WHERE id = 1"), "one")
        self.assertFalse(any(event.get("status") == "abandoned"
                             for event in read_log_events(self.coord)))

    def test_cli_and_entry_point(self):
        help_result = run_script("agents.py", "--help")
        self.assertEqual(help_result.returncode, 0, help_result.stderr)
        checkout = run_script("genealogie.py", "agents", self.db, "checkout", "alice", "--json")
        self.assertEqual(checkout.returncode, 0, checkout.stderr)
        meta = json.loads(checkout.stdout)
        self.assertTrue(Path(meta["work_path"]).is_file())
        status = run_script("genealogie.py", "parallel", self.db, "status", "alice", "--json")
        self.assertEqual(status.returncode, 0, status.stderr)
        self.assertEqual(json.loads(status.stdout)["checkouts"][0]["status"], "active")
        change_work(meta, ["UPDATE items SET name = 'cli' WHERE id = 1"])
        dry = run_script("agents.py", self.db, "merge", "alice", "--essai", "--json")
        self.assertEqual(dry.returncode, 0, dry.stderr)
        self.assertEqual(json.loads(dry.stdout)["status"], "dry-run")
        bad = run_script("agents.py", self.db, "lock", "acquire", "alice",
                         "question:1", "--ttl", "0", "--json")
        self.assertEqual(bad.returncode, 1)
        self.assertEqual(json.loads(bad.stdout)["code"], "agents.bad_ttl")


class PurgeTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.db = Path(self.temporary.name) / "base.sqlite"
        create_minimal(self.db)
        self.coord = Coordination(self.db)
        self.backups = self.coord.root / "backups"

    def merge_one_change(self, agent, name):
        checkout = self.coord.checkout(agent)
        conn = sqlite3.connect(checkout["work_path"])
        conn.execute("INSERT INTO items(name) VALUES(?)", (name,))
        conn.commit()
        conn.close()
        return checkout, self.coord.merge(agent, checkout["checkout_id"])

    def old_backup(self, day, hour="120000", mark="0" * 8):
        self.backups.mkdir(parents=True, exist_ok=True)
        path = self.backups / "{}.avant-merge-{}-{}-{}.bak".format(
            self.db.name, day, hour, mark)
        path.write_bytes(b"old")
        return path

    def test_merge_removes_only_its_own_databases(self):
        pending = self.coord.checkout("bob")
        checkout, result = self.merge_one_change("alice", "three")
        directory = Path(checkout["work_path"]).parent
        self.assertEqual(result["status"], "merged")
        self.assertEqual([path.name for path in directory.iterdir()], ["meta.json"])
        self.assertEqual(result["purge"]["errors"], [])
        self.assertGreater(result["purge"]["freed_bytes"], 0)
        self.assertTrue(Path(result["backup"]).is_file())
        self.assertTrue(Path(pending["base_path"]).is_file())
        self.assertTrue(Path(pending["work_path"]).is_file())
        self.assertEqual(verify_log(self.coord)["status"], "ok")

    def test_dry_run_and_abandon_keep_databases(self):
        checkout = self.coord.checkout("alice")
        self.coord.merge("alice", checkout["checkout_id"], dry_run=True)
        self.coord.abandon("alice", checkout["checkout_id"])
        self.assertTrue(Path(checkout["base_path"]).is_file())
        self.assertTrue(Path(checkout["work_path"]).is_file())

    def test_backup_rotation(self):
        days = ["202001{:02d}".format(day) for day in range(1, 11)]
        last = {day: self.old_backup(day, "180000") for day in days}
        morning = {day: self.old_backup(day, "080000") for day in days}
        manual = self.backups / "copie-manuelle.bak"
        manual.write_bytes(b"manual")
        needed = morning[days[0]]
        interrupted = self.coord.checkout("bob")
        meta = self.coord.load_meta("bob", interrupted["checkout_id"])
        meta.update(status="uncertain", backup=str(needed))
        self.coord.save_meta(meta)
        _checkout, result = self.merge_one_change("alice", "three")
        kept = set(self.backups.glob("*.bak"))
        # New backup's day + the six previous days, then the three latest files.
        expected = {last[day] for day in days[-6:]}
        expected |= {morning[days[-1]], Path(result["backup"]), manual, needed}
        self.assertEqual(kept, expected)

    def test_purge_failure_does_not_fail_the_merge(self):
        with mock.patch.object(Path, "unlink", autospec=True,
                               side_effect=PermissionError("busy")):
            report = self.coord.purge_after_merge(self.coord.checkout("alice"))
        self.assertEqual(report["removed_files"], 0)
        self.assertEqual(len(report["errors"]), 2)
        with mock.patch.object(self.coord, "obsolete_backups",
                               side_effect=ValueError("bad meta")):
            _checkout, result = self.merge_one_change("bob", "three")
        self.assertEqual(result["status"], "merged")
        self.assertEqual(result["purge"]["errors"], ["bad meta"])


if __name__ == "__main__":
    unittest.main(verbosity=2)
