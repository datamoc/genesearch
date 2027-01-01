#!/usr/bin/env python3
"""Local, conservative coordination for cooperative genesearch agents.

Shared readers use the canonical database. Writers use checkout copies and merge
relational rows with a three-way comparison. This module is stdlib-only and never
contacts an external service. Locks coordinate cooperative local agents; they are
not a security boundary against a malicious local process.
"""
import base64
import hashlib
import json
import os
import re
import shutil
import sqlite3
import threading
import time
import uuid
from contextlib import contextmanager
from datetime import datetime, timezone
from pathlib import Path

if os.name == "nt":
    import ctypes
    import msvcrt
    from ctypes import wintypes

    _KERNEL32 = ctypes.WinDLL("kernel32", use_last_error=True)
    _KERNEL32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    _KERNEL32.OpenProcess.restype = wintypes.HANDLE
    _KERNEL32.CloseHandle.argtypes = [wintypes.HANDLE]
    _KERNEL32.CloseHandle.restype = wintypes.BOOL
else:
    import fcntl

from schema_utils import rebuild_fts

AGENT_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$")
CHECKOUT_RE = re.compile(r"^[a-f0-9]{32}$")
RESOURCE_RE = re.compile(
    r"^(?:question:[0-9]+|site:[a-z0-9.-]+|browser:[A-Za-z0-9._-]+)$"
)
IMMUTABLE_TABLES = {"readings", "claims"}
MISSING = object()
ZERO_HASH = "0" * 64
ORPHAN_TTL = 60.0
REGISTRY_THREAD_LOCK = threading.RLock()


class CoordinationError(Exception):
    """An expected coordination error with an i18n message key."""

    def __init__(self, key, **values):
        self.key = key
        self.values = values
        super().__init__(key)


class LockBusy(CoordinationError):
    """A fresh lock belongs to another agent."""


def utc_now():
    return datetime.now(timezone.utc)


def iso_time(value=None):
    return (value or utc_now()).isoformat()


def canonical_json(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True,
                      separators=(",", ":"))


def typed_value(value):
    if value is None:
        return ["null"]
    if isinstance(value, bytes):
        return ["blob", base64.b64encode(value).decode("ascii")]
    if isinstance(value, int):
        return ["int", str(value)]
    if isinstance(value, float):
        return ["float", repr(value)]
    return ["text", str(value)]


def typed_row(row):
    return [typed_value(value) for value in row]


def row_json(row):
    return canonical_json(typed_row(row))


def row_hash(row):
    if row is MISSING or row is None:
        return None
    return hashlib.sha256(row_json(row).encode("utf-8")).hexdigest()


def key_json(key):
    return canonical_json([typed_value(value) for value in key])


def quote_identifier(name):
    return '"' + name.replace('"', '""') + '"'


def validate_agent(agent):
    if not isinstance(agent, str) or not AGENT_RE.fullmatch(agent):
        raise CoordinationError("agents.bad_agent", agent=str(agent))
    return agent


def validate_checkout_id(checkout_id):
    if not isinstance(checkout_id, str) or not CHECKOUT_RE.fullmatch(checkout_id):
        raise CoordinationError("agents.bad_checkout", checkout=str(checkout_id))
    return checkout_id


def validate_resource(resource, internal=False):
    if internal and resource == "@merge":
        return resource
    if not isinstance(resource, str) or len(resource) > 220 \
            or not RESOURCE_RE.fullmatch(resource):
        raise CoordinationError("agents.bad_resource", resource=str(resource))
    return resource


def validate_ttl(ttl):
    try:
        value = int(ttl)
    except (TypeError, ValueError):
        raise CoordinationError("agents.bad_ttl", ttl=str(ttl))
    if value < 1 or value > 86400:
        raise CoordinationError("agents.bad_ttl", ttl=str(value))
    return value


def retry_file_operation(operation, timeout=5.0):
    """Retry transient Windows sharing violations (WinError 32)."""
    deadline = time.monotonic() + timeout
    while True:
        try:
            return operation()
        except PermissionError:
            if time.monotonic() >= deadline:
                raise
            time.sleep(0.01)


@contextmanager
def registry_lock(coordination, timeout=60.0):
    """Serialize lock-registry operations across threads and processes."""
    timeout = max(0.0, float(timeout))
    deadline = time.monotonic() + timeout
    if not REGISTRY_THREAD_LOCK.acquire(timeout=timeout):
        raise CoordinationError("agents.registry_busy")
    try:
        coordination.root.mkdir(parents=True, exist_ok=True)
        path = coordination.root / "registry.lock"
        with path.open("a+b") as stream:
            if stream.read(1) == b"":
                stream.write(b"\0")
                stream.flush()
                os.fsync(stream.fileno())
            while True:
                stream.seek(0)
                try:
                    if os.name == "nt":
                        msvcrt.locking(stream.fileno(), msvcrt.LK_NBLCK, 1)
                    else:
                        fcntl.flock(stream.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
                    break
                except OSError as error:
                    if time.monotonic() >= deadline:
                        raise CoordinationError("agents.registry_busy") from error
                    time.sleep(0.05)
            try:
                yield
            finally:
                stream.seek(0)
                if os.name == "nt":
                    msvcrt.locking(stream.fileno(), msvcrt.LK_UNLCK, 1)
                else:
                    fcntl.flock(stream.fileno(), fcntl.LOCK_UN)
    finally:
        REGISTRY_THREAD_LOCK.release()


def write_bytes_atomic(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(path.name + ".tmp-" + uuid.uuid4().hex)
    try:
        with temporary.open("wb") as stream:
            stream.write(data)
            stream.flush()
            os.fsync(stream.fileno())
        retry_file_operation(lambda: os.replace(str(temporary), str(path)))
    finally:
        if temporary.exists():
            retry_file_operation(lambda: temporary.unlink())


def write_json_atomic(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(path.name + ".tmp-" + uuid.uuid4().hex)
    try:
        with temporary.open("w", encoding="utf-8") as stream:
            json.dump(value, stream, ensure_ascii=False, sort_keys=True, indent=2)
            stream.flush()
            os.fsync(stream.fileno())
        retry_file_operation(lambda: os.replace(str(temporary), str(path)))
    finally:
        if temporary.exists():
            retry_file_operation(lambda: temporary.unlink())


def read_json(path):
    def read():
        with path.open(encoding="utf-8") as stream:
            return json.load(stream)
    return retry_file_operation(read)


def connect_readonly(path):
    uri = path.resolve().as_uri() + "?mode=ro"
    conn = sqlite3.connect(uri, uri=True, timeout=60, isolation_level=None)
    conn.row_factory = sqlite3.Row
    conn.execute("PRAGMA query_only = ON")
    conn.execute("PRAGMA busy_timeout = 60000")
    return conn


def backup_sqlite(source_path, destination_path, heartbeat=None):
    """Create a consistent backup through a separate source connection."""
    source_path = Path(source_path)
    destination_path = Path(destination_path)
    if destination_path.exists():
        raise CoordinationError("agents.backup_exists", path=str(destination_path))
    destination_path.parent.mkdir(parents=True, exist_ok=True)
    source = sqlite3.connect(str(source_path), timeout=60)
    destination = sqlite3.connect(str(destination_path))
    try:
        source.execute("PRAGMA busy_timeout = 60000")
        if heartbeat:
            heartbeat()
            source.backup(destination, pages=128, sleep=0.01,
                          progress=lambda _status, _remaining, _total: heartbeat())
            heartbeat()
        else:
            source.backup(destination)
    finally:
        destination.close()
        source.close()
    return destination_path


def schema_signature(conn):
    rows = conn.execute("""
        SELECT type, name, tbl_name, sql FROM sqlite_master
        WHERE name NOT LIKE 'sqlite_%'
          AND name NOT GLOB 'recherche_fts_*'
        ORDER BY type, name
    """).fetchall()
    return [
        {"type": row["type"], "name": row["name"],
         "table": row["tbl_name"], "sql": row["sql"]}
        for row in rows
    ]


def user_tables(conn):
    rows = conn.execute("""
        SELECT name, sql FROM sqlite_master
        WHERE type = 'table' AND name NOT LIKE 'sqlite_%'
        ORDER BY name
    """).fetchall()
    tables = []
    for row in rows:
        name = row["name"]
        if name == "recherche_fts" or name.startswith("recherche_fts_"):
            continue
        sql = row["sql"] or ""
        if re.match(r"^\s*CREATE\s+VIRTUAL\s+TABLE\b", sql, re.IGNORECASE):
            raise CoordinationError("agents.virtual_unsupported", table=name)
        tables.append(name)
    return tables


def table_layout(conn, table):
    quoted = quote_identifier(table)
    info = conn.execute("PRAGMA table_info(" + quoted + ")").fetchall()
    columns = [row["name"] for row in info]
    types = {row["name"]: (row["type"] or "") for row in info}
    not_null = {row["name"]: bool(row["notnull"]) for row in info}
    pk_columns = [row["name"] for row in sorted(
        (row for row in info if row["pk"]), key=lambda row: row["pk"])]
    key_columns = pk_columns
    if not key_columns:
        indexes = conn.execute("PRAGMA index_list(" + quoted + ")").fetchall()
        candidates = []
        for index in indexes:
            if not index["unique"] or index["partial"]:
                continue
            name = index["name"]
            key_info = conn.execute(
                "PRAGMA index_info(" + quote_identifier(name) + ")").fetchall()
            candidate = [row["name"] for row in key_info]
            if candidate and all(column in not_null and not_null[column]
                                 for column in candidate):
                candidates.append((name, candidate))
        if candidates:
            key_columns = sorted(candidates)[0][1]
    return {
        "columns": columns,
        "types": types,
        "pk_columns": pk_columns,
        "key_columns": key_columns,
        "key_indices": [columns.index(column) for column in key_columns],
    }


def take_snapshot(conn, start_transaction=False, heartbeat=None):
    """Read a consistent schema/row snapshot and compute a stable logical hash."""
    conn.row_factory = sqlite3.Row
    started = False
    if start_transaction:
        conn.execute("BEGIN")
        started = True
    try:
        if heartbeat:
            heartbeat()
        signature = schema_signature(conn)
        tables = {}
        digest = hashlib.sha256()
        digest.update(canonical_json(signature).encode("utf-8"))
        for table in user_tables(conn):
            if heartbeat:
                heartbeat()
            layout = table_layout(conn, table)
            rows = conn.execute("SELECT * FROM " + quote_identifier(table)).fetchall()
            if heartbeat:
                heartbeat()
            all_rows = [tuple(row) for row in rows]
            keyed_rows = None
            if layout["key_columns"]:
                keyed_rows = {}
                for row in all_rows:
                    key = tuple(row[index] for index in layout["key_indices"])
                    if any(value is None for value in key):
                        raise CoordinationError("agents.key_null", table=table)
                    token = key_json(key)
                    if token in keyed_rows:
                        raise CoordinationError("agents.duplicate_key", table=table)
                    keyed_rows[token] = {"key_value": key, "row": row}
            ordered = sorted(all_rows, key=row_json)
            fingerprint = hashlib.sha256(
                canonical_json([typed_row(row) for row in ordered]).encode("utf-8")
            ).hexdigest()
            tables[table] = {
                "layout": layout,
                "rows": keyed_rows,
                "all_rows": all_rows,
                "fingerprint": fingerprint,
            }
            digest.update(table.encode("utf-8"))
            digest.update(canonical_json(layout["columns"]).encode("utf-8"))
            for row in ordered:
                digest.update(row_json(row).encode("utf-8"))
        if started:
            conn.commit()
        return {"signature": signature, "tables": tables,
                "hash": digest.hexdigest()}
    except Exception:
        if started:
            conn.rollback()
        raise


def same_row(left, right):
    if left is MISSING or right is MISSING:
        return left is right
    return row_json(left) == row_json(right)


def entry_row(entry):
    return MISSING if entry is None else entry["row"]


def build_plan(base, local, remote):
    operations = []
    conflicts = []
    for table in sorted(base["tables"]):
        base_table = base["tables"][table]
        local_table = local["tables"][table]
        remote_table = remote["tables"][table]
        layouts = (base_table["layout"], local_table["layout"],
                   remote_table["layout"])
        if any(layout["columns"] != layouts[0]["columns"] or
               layout["key_columns"] != layouts[0]["key_columns"]
               for layout in layouts[1:]):
            raise CoordinationError("agents.schema_changed", table=table)
        if not layouts[0]["key_columns"]:
            fingerprints = {base_table["fingerprint"],
                            local_table["fingerprint"],
                            remote_table["fingerprint"]}
            if len(fingerprints) != 1:
                raise CoordinationError("agents.key_required", table=table)
            continue
        keys = set(base_table["rows"]) | set(local_table["rows"]) | set(remote_table["rows"])
        for token in sorted(keys):
            base_entry = base_table["rows"].get(token)
            local_entry = local_table["rows"].get(token)
            remote_entry = remote_table["rows"].get(token)
            before = entry_row(base_entry)
            local_row = entry_row(local_entry)
            remote_row = entry_row(remote_entry)
            key_value = (local_entry or base_entry or remote_entry)["key_value"]
            if table == "schema_version" and (
                    not same_row(local_row, before)
                    or not same_row(remote_row, before)):
                conflicts.append({
                    "table": table, "key": token,
                    "reason": "schema_version",
                    "base_hash": row_hash(before),
                    "local_hash": row_hash(local_row),
                    "remote_hash": row_hash(remote_row),
                })
                continue
            if table in IMMUTABLE_TABLES and before is not MISSING \
                    and not same_row(local_row, before):
                conflicts.append({
                    "table": table, "key": token,
                    "reason": "immutable",
                    "base_hash": row_hash(before),
                    "local_hash": row_hash(local_row),
                    "remote_hash": row_hash(remote_row),
                })
                continue
            if table in IMMUTABLE_TABLES and before is not MISSING \
                    and not same_row(remote_row, before):
                conflicts.append({
                    "table": table, "key": token,
                    "reason": "immutable_remote",
                    "base_hash": row_hash(before),
                    "local_hash": row_hash(local_row),
                    "remote_hash": row_hash(remote_row),
                })
                continue
            if same_row(local_row, remote_row) or same_row(local_row, before):
                continue
            if not same_row(remote_row, before):
                conflicts.append({
                    "table": table, "key": token,
                    "reason": "concurrent",
                    "base_hash": row_hash(before),
                    "local_hash": row_hash(local_row),
                    "remote_hash": row_hash(remote_row),
                })
                continue
            if before is MISSING:
                action = "insert"
            elif local_row is MISSING:
                action = "delete"
            else:
                action = "update"
            operations.append({
                "table": table, "action": action,
                "key_value": key_value, "key": token,
                "row_value": None if local_row is MISSING else local_row,
            })
    counts = {action: sum(1 for operation in operations
                          if operation["action"] == action)
              for action in ("insert", "update", "delete")}
    return {"operations": operations, "conflicts": conflicts, "counts": counts}


def public_operations(operations):
    return [{"table": operation["table"], "action": operation["action"],
             "key": operation["key"]} for operation in operations]


def apply_plan(conn, remote, plan, heartbeat=None):
    layouts = {table: value["layout"] for table, value in remote["tables"].items()}
    ordered = sorted(plan["operations"],
                     key=lambda operation: (
                         {"delete": 0, "update": 1, "insert": 2}[operation["action"]],
                         operation["table"], operation["key"]))
    for index, operation in enumerate(ordered):
        table = operation["table"]
        layout = layouts[table]
        columns = layout["columns"]
        key_columns = layout["key_columns"]
        key_indices = layout["key_indices"]
        key_value = operation["key_value"]
        quoted_table = quote_identifier(table)
        where = " AND ".join(quote_identifier(column) + " IS ?"
                             for column in key_columns)
        if operation["action"] == "delete":
            conn.execute("DELETE FROM " + quoted_table + " WHERE " + where,
                         tuple(key_value))
        elif operation["action"] == "insert":
            conn.execute(
                "INSERT INTO " + quoted_table + " (" +
                ", ".join(quote_identifier(column) for column in columns) +
                ") VALUES (" + ", ".join("?" for _ in columns) + ")",
                tuple(operation["row_value"]))
        else:
            changed = [column for column in columns if column not in key_columns]
            if changed:
                assignments = ", ".join(quote_identifier(column) + " = ?"
                                        for column in changed)
                values = [operation["row_value"][columns.index(column)]
                          for column in changed]
                conn.execute("UPDATE " + quoted_table + " SET " + assignments +
                             " WHERE " + where, tuple(values) + tuple(key_value))
        if heartbeat and index % 50 == 0:
            heartbeat()
    violations = conn.execute("PRAGMA foreign_key_check").fetchall()
    if violations:
        raise CoordinationError("agents.fk_violation", count=len(violations))
    integrity = conn.execute("PRAGMA integrity_check").fetchone()[0]
    if integrity != "ok":
        raise CoordinationError("agents.integrity", result=str(integrity))
    fts = conn.execute(
        "SELECT 1 FROM sqlite_master WHERE name = 'recherche_fts'").fetchone()
    if fts:
        rebuild_fts(conn)


def event_hash(event):
    payload = {key: value for key, value in event.items() if key != "event_hash"}
    return hashlib.sha256(canonical_json(payload).encode("utf-8")).hexdigest()


def scan_log(coordination):
    path = coordination.log_path
    if not path.exists():
        return {"events": [], "invalid_line": None, "trailing": False,
                "prefix": b"", "data": b""}
    data = path.read_bytes()
    lines = data.splitlines(keepends=True)
    events = []
    previous = ZERO_HASH
    for index, raw in enumerate(lines):
        line_number = index + 1
        if not raw.strip():
            continue
        try:
            event = json.loads(raw.decode("utf-8"))
            if not isinstance(event, dict):
                raise ValueError("event is not an object")
            if event.get("previous_hash") != previous \
                    or event.get("event_hash") != event_hash(event):
                raise ValueError("hash chain mismatch")
            if not event.get("event_id"):
                raise ValueError("missing event_id")
        except (ValueError, KeyError, TypeError, AttributeError) as error:
            trailing = not any(later.strip() for later in lines[index + 1:])
            return {"events": events, "invalid_line": line_number,
                    "trailing": trailing, "prefix": b"".join(lines[:index]),
                    "data": data, "error": error}
        events.append(event)
        previous = event["event_hash"]
    return {"events": events, "invalid_line": None, "trailing": False,
            "prefix": data, "data": data}


def _read_log_events_unlocked(coordination):
    scan = scan_log(coordination)
    if scan["invalid_line"] is not None:
        raise CoordinationError("agents.log_invalid",
                                line=scan["invalid_line"]) from scan.get("error")
    return scan["events"]


def read_log_events(coordination):
    with registry_lock(coordination):
        return _read_log_events_unlocked(coordination)


def log_hash_state(events):
    """Return (valid, expected_current_hash) for merged database states.

    Each prepared/merged/aborted event re-anchors the hash actually observed.
    A newer prepared supersedes older ones, but only a merged/aborted event
    with the same merge_id clears the pending prepared. Recovery commands may
    therefore finish in a different order without poisoning the whole log.
    """
    expected = None
    pending = None
    for event in events:
        status = event.get("status")
        merge_id = event.get("merge_id") or event.get("event_id")
        if status == "prepared":
            before = event.get("before_hash")
            if not before or not merge_id:
                return False, None
            expected = before
            pending = merge_id
        elif status == "merged":
            before = event.get("before_hash")
            after = event.get("after_hash")
            if not before or not after or not merge_id:
                return False, None
            expected = after
            if pending == merge_id:
                pending = None
        elif status == "aborted":
            before = event.get("before_hash")
            if not merge_id:
                return False, None
            if before:
                expected = before
            if pending == merge_id:
                if not before:
                    return False, None
                pending = None
    return pending is None, expected


def append_log(coordination, event):
    with registry_lock(coordination):
        coordination.root.mkdir(parents=True, exist_ok=True)
        events = _read_log_events_unlocked(coordination)
        previous = events[-1]["event_hash"] if events else ZERO_HASH
        event = dict(event)
        event.setdefault("event_id", uuid.uuid4().hex)
        event["previous_hash"] = previous
        event["event_hash"] = event_hash(event)
        separator = b""
        if coordination.log_path.exists() and coordination.log_path.stat().st_size:
            with coordination.log_path.open("rb") as existing:
                existing.seek(-1, os.SEEK_END)
                if existing.read(1) not in (b"\n", b"\r"):
                    separator = b"\n"
        payload = (canonical_json(event) + "\n").encode("utf-8")
        with coordination.log_path.open("ab") as stream:
            stream.write(separator + payload)
            stream.flush()
            os.fsync(stream.fileno())
        return event


def _verify_log_unlocked(coordination):
    events = _read_log_events_unlocked(coordination)
    return {
        "status": "ok", "events": len(events),
        "last_hash": events[-1]["event_hash"] if events else ZERO_HASH,
    }


def verify_log(coordination):
    acquire_lock(coordination, "verify-log", "@merge", ttl=300,
                 reason="verify-log", internal=True)
    try:
        with registry_lock(coordination):
            return _verify_log_unlocked(coordination)
    finally:
        release_lock(coordination, "verify-log", "@merge", internal=True)


def repair_log(coordination, accepted=False, backup_path=None):
    """Truncate only a corrupt suffix, after an explicit accepted repair."""
    acquire_lock(coordination, "repair-log", "@merge", ttl=300,
                 reason="repair-log", internal=True)
    try:
        with registry_lock(coordination):
            scan = scan_log(coordination)
            if scan["invalid_line"] is None:
                return {"status": "ok", "repaired": False,
                        "events": len(scan["events"])}
            if not scan["trailing"]:
                raise CoordinationError("agents.log_repair_refused",
                                        line=scan["invalid_line"])
            if not accepted:
                raise CoordinationError("agents.repair_accept_required",
                                        line=scan["invalid_line"])
            if backup_path is None:
                stamp = utc_now().strftime("%Y%m%d-%H%M%S")
                destination = coordination.root / "backups" / (
                    coordination.log_path.name + ".avant-reparation-" + stamp +
                    "-" + uuid.uuid4().hex[:8] + ".bak")
            else:
                destination = Path(backup_path).expanduser().resolve()
            if destination.exists():
                raise CoordinationError("agents.backup_exists",
                                        path=str(destination))
            removed = len(scan["data"]) - len(scan["prefix"])
            write_bytes_atomic(destination, scan["data"])
            write_bytes_atomic(coordination.log_path, scan["prefix"])
            _read_log_events_unlocked(coordination)
        event = append_log(coordination, {
            "status": "repair", "agent": "repair-log",
            "invalid_line": scan["invalid_line"], "removed_bytes": removed,
            "valid_events": len(scan["events"]), "backup": str(destination),
            "timestamp": iso_time(),
        })
        return {"status": "repaired", "repaired": True,
                "events": len(scan["events"]) + 1,
                "invalid_line": scan["invalid_line"],
                "removed_bytes": removed, "backup": str(destination),
                "event_id": event["event_id"]}
    finally:
        release_lock(coordination, "repair-log", "@merge", internal=True)


# Automatic backups kept after a merge: the most recent ones, whatever their
# date, plus the last one of each of the most recent days.
BACKUPS_KEPT = 3
BACKUP_DAYS_KEPT = 7


class Coordination:
    def __init__(self, db_path):
        try:
            self.db_path = Path(db_path).expanduser().resolve(strict=True)
        except OSError as error:
            raise CoordinationError("agents.db_not_found", db=str(db_path)) from error
        if not self.db_path.is_file():
            raise CoordinationError("agents.db_not_found", db=str(db_path))
        identity = os.path.normcase(str(self.db_path)).encode("utf-8")
        self.key = hashlib.sha256(identity).hexdigest()[:16]
        self.root = self.db_path.parent / "agents" / ".coordination" / self.key
        self.log_path = self.root / "merge-log.jsonl"

    def checkout_path(self, agent, checkout_id):
        validate_agent(agent)
        validate_checkout_id(checkout_id)
        return self.root / "checkouts" / agent / checkout_id

    def load_meta(self, agent, checkout_id):
        path = self.checkout_path(agent, checkout_id) / "meta.json"
        if not path.is_file():
            raise CoordinationError("agents.no_checkout", agent=agent)
        meta = read_json(path)
        if meta.get("agent") != agent or Path(meta.get("db_path", "")) != self.db_path:
            raise CoordinationError("agents.checkout_mismatch", checkout=checkout_id)
        return meta

    def save_meta(self, meta):
        path = self.checkout_path(meta["agent"], meta["checkout_id"]) / "meta.json"
        write_json_atomic(path, meta)

    def select_checkout(self, agent, checkout_id=None, active_only=True):
        validate_agent(agent)
        if checkout_id:
            meta = self.load_meta(agent, checkout_id)
            if active_only and meta.get("status") != "active":
                raise CoordinationError("agents.checkout_inactive", checkout=checkout_id)
            return meta
        directory = self.root / "checkouts" / agent
        all_metas = [read_json(path) for path in directory.glob("*/meta.json")] \
            if directory.exists() else []
        metas = [meta for meta in all_metas
                 if not active_only or meta.get("status") == "active"]
        if not metas:
            if active_only and len(all_metas) == 1:
                raise CoordinationError(
                    "agents.checkout_inactive",
                    checkout=all_metas[0]["checkout_id"])
            if active_only and all_metas:
                raise CoordinationError("agents.checkout_required")
            raise CoordinationError("agents.no_checkout", agent=agent)
        if len(metas) > 1:
            raise CoordinationError("agents.checkout_required")
        return metas[0]

    def public_meta(self, meta):
        result = dict(meta)
        directory = self.checkout_path(meta["agent"], meta["checkout_id"])
        result["base_path"] = str(directory / "base.db")
        result["work_path"] = str(directory / "work.db")
        return result

    def checkout(self, agent):
        validate_agent(agent)
        checkout_id = uuid.uuid4().hex
        directory = self.checkout_path(agent, checkout_id)
        directory.mkdir(parents=True, exist_ok=False)
        base_path = directory / "base.db"
        work_path = directory / "work.db"
        try:
            backup_sqlite(self.db_path, base_path)
            shutil.copyfile(str(base_path), str(work_path))
            conn = connect_readonly(base_path)
            try:
                base_hash = take_snapshot(conn, start_transaction=True)["hash"]
            finally:
                conn.close()
            meta = {
                "agent": agent, "checkout_id": checkout_id,
                "db_path": str(self.db_path), "status": "active",
                "base_hash": base_hash,
                "created_at": iso_time(), "updated_at": iso_time(),
            }
            self.save_meta(meta)
            return self.public_meta(meta)
        except Exception:
            shutil.rmtree(str(directory), ignore_errors=True)
            raise

    def status(self, agent, checkout_id=None):
        validate_agent(agent)
        if checkout_id:
            metas = [self.load_meta(agent, checkout_id)]
        else:
            directory = self.root / "checkouts" / agent
            metas = [read_json(path) for path in directory.glob("*/meta.json")] \
                if directory.exists() else []
        metas.sort(key=lambda meta: meta.get("created_at", ""))
        return {"agent": agent,
                "checkouts": [self.public_meta(meta) for meta in metas]}

    def select_abandonable(self, agent, checkout_id, force=False):
        meta = self.select_checkout(agent, checkout_id, active_only=False)
        status = meta.get("status")
        if status == "active":
            return meta
        if status in ("merging", "uncertain"):
            if force and meta.get("recovery_attempted"):
                return meta
            raise CoordinationError("agents.recover_first", checkout=checkout_id)
        raise CoordinationError("agents.checkout_inactive", checkout=checkout_id)

    def abandon(self, agent, checkout_id, force=False):
        meta = self.select_abandonable(agent, checkout_id, force=force)
        lock = acquire_lock(self, agent, "@merge", ttl=3600,
                            reason="abandon", internal=True)
        try:
            meta = self.select_abandonable(agent, checkout_id, force=force)
            forced = force and meta.get("status") != "active"
            meta["status"] = "abandoned"
            meta["updated_at"] = iso_time()
            # Save the inactive state first: a crash may lose the audit event,
            # but must never leave an abandoned checkout available for merge.
            self.save_meta(meta)
            event = append_log(self, {
                "event_id": uuid.uuid4().hex, "timestamp": iso_time(),
                "agent": agent, "checkout_id": checkout_id,
                "status": "abandoned", "base_hash": meta["base_hash"],
                "forced": bool(forced),
            })
            result = self.public_meta(meta)
            result["event_id"] = event["event_id"]
            return result
        finally:
            release_lock(self, agent, "@merge", internal=True)

    def purge_after_merge(self, meta):
        """Free the disk space a finished merge no longer needs.

        Only the databases of this merged checkout and automatic backups are
        removed: meta.json, the log and every unmerged checkout stay. The merge
        is already committed, so a failure here is reported, never raised.
        """
        report = {"removed_files": 0, "freed_bytes": 0, "errors": []}
        try:
            directory = self.checkout_path(meta["agent"], meta["checkout_id"])
            obsolete = [directory / (name + suffix)
                        for name in ("base.db", "work.db")
                        for suffix in ("", "-wal", "-shm")]
            obsolete += self.obsolete_backups()
        except Exception as error:
            report["errors"].append(str(error))
            return report
        for path in obsolete:
            try:
                size = path.stat().st_size
                path.unlink()
            except FileNotFoundError:
                continue
            except OSError as error:
                report["errors"].append(str(error))
                continue
            report["removed_files"] += 1
            report["freed_bytes"] += size
        return report

    def obsolete_backups(self):
        pattern = re.compile(re.escape(self.db_path.name) +
                             r"\.avant-merge-(\d{8})-\d{6}-[0-9a-f]{8}\.bak")
        dated = []
        for path in (self.root / "backups").glob("*.bak"):
            match = pattern.fullmatch(path.name)
            if match:
                dated.append((path.name, match.group(1), path))
        dated.sort()
        last_of_day = {day: path for _name, day, path in dated}
        kept = {path for _name, _day, path in dated[-BACKUPS_KEPT:]}
        kept.update(last_of_day[day]
                    for day in sorted(last_of_day)[-BACKUP_DAYS_KEPT:])
        # An interrupted merge may still need its own backup.
        for meta_path in self.root.glob("checkouts/*/*/meta.json"):
            other = read_json(meta_path)
            if other.get("status") != "merged" and other.get("backup"):
                kept.add(Path(other["backup"]))
        return [path for _name, _day, path in dated if path not in kept]

    def merge(self, agent, checkout_id=None, dry_run=False, backup_path=None):
        meta = self.select_checkout(agent, checkout_id)
        checkout_id = meta["checkout_id"]
        directory = self.checkout_path(agent, checkout_id)
        base_path = directory / "base.db"
        work_path = directory / "work.db"
        merge_id = uuid.uuid4().hex
        lock = acquire_lock(self, agent, "@merge", ttl=3600,
                            reason="merge " + merge_id, internal=True)
        canonical = None
        commit_attempted = False
        state_saved = False
        prepared_logged = False
        rollback_complete = False
        result = None
        heartbeat = lambda: heartbeat_lock(self, agent, "@merge", internal=True)
        try:
            # Re-read after acquiring the merge lock: another command may have
            # changed the checkout state while this command was waiting.
            meta = self.select_checkout(agent, checkout_id)
            base_conn = connect_readonly(base_path)
            work_conn = connect_readonly(work_path)
            try:
                base = take_snapshot(base_conn, start_transaction=True,
                                     heartbeat=heartbeat)
                local = take_snapshot(work_conn, start_transaction=True,
                                      heartbeat=heartbeat)
            finally:
                base_conn.close()
                work_conn.close()
            if base["hash"] != meta["base_hash"]:
                raise CoordinationError("agents.base_changed", checkout=checkout_id)
            canonical = sqlite3.connect(str(self.db_path), timeout=60,
                                        isolation_level=None)
            canonical.row_factory = sqlite3.Row
            canonical.execute("PRAGMA foreign_keys = ON")
            canonical.execute("PRAGMA busy_timeout = 60000")
            canonical.execute("BEGIN IMMEDIATE")
            canonical.execute("PRAGMA defer_foreign_keys = ON")
            try:
                remote = take_snapshot(canonical, heartbeat=heartbeat)
                if base["signature"] != local["signature"] \
                        or base["signature"] != remote["signature"]:
                    raise CoordinationError("agents.schema_changed")
                plan = build_plan(base, local, remote)
                result = {
                    "merge_id": merge_id, "agent": agent,
                    "checkout_id": checkout_id,
                    "base_hash": base["hash"], "before_hash": remote["hash"],
                    "counts": plan["counts"],
                    "operations": public_operations(plan["operations"]),
                    "conflicts": plan["conflicts"],
                }
                if plan["conflicts"]:
                    canonical.rollback()
                    rollback_complete = True
                    result["status"] = "conflict"
                    if not dry_run:
                        event = append_log(self, dict(result, timestamp=iso_time()))
                        result["event_id"] = event["event_id"]
                    return result
                if dry_run:
                    canonical.rollback()
                    result["status"] = "dry-run"
                    return result
                if backup_path:
                    destination = Path(backup_path).expanduser().resolve()
                else:
                    stamp = utc_now().strftime("%Y%m%d-%H%M%S")
                    destination = self.root / "backups" / (
                        self.db_path.name + ".avant-merge-" + stamp + "-" +
                        merge_id[:8] + ".bak")
                backup_sqlite(self.db_path, destination, heartbeat=heartbeat)
                result["backup"] = str(destination)
                meta["status"] = "merging"
                meta["merge_id"] = merge_id
                meta["backup"] = str(destination)
                meta["before_hash"] = remote["hash"]
                meta["updated_at"] = iso_time()
                self.save_meta(meta)
                state_saved = True
                prepared = append_log(self, dict(
                    result, status="prepared", timestamp=iso_time()))
                prepared_logged = True
                result["prepared_event_id"] = prepared["event_id"]
                apply_plan(canonical, remote, plan, heartbeat=heartbeat)
                base_check = connect_readonly(base_path)
                work_check = connect_readonly(work_path)
                try:
                    current_base = take_snapshot(
                        base_check, start_transaction=True, heartbeat=heartbeat)
                    current_local = take_snapshot(
                        work_check, start_transaction=True, heartbeat=heartbeat)
                finally:
                    base_check.close()
                    work_check.close()
                if current_base["hash"] != base["hash"]:
                    raise CoordinationError("agents.base_changed",
                                            checkout=checkout_id)
                if current_local["hash"] != local["hash"]:
                    raise CoordinationError("agents.work_changed",
                                            checkout=checkout_id)
                after = take_snapshot(canonical, heartbeat=heartbeat)
                meta["expected_after_hash"] = after["hash"]
                self.save_meta(meta)
                commit_attempted = True
                canonical.commit()
                result["after_hash"] = after["hash"]
                result["status"] = "merged"
                event = append_log(self, dict(result, timestamp=iso_time()))
                result["event_id"] = event["event_id"]
                meta["status"] = "merged"
                meta["merge_id"] = merge_id
                meta["after_hash"] = after["hash"]
                meta["updated_at"] = iso_time()
                self.save_meta(meta)
                result["purge"] = self.purge_after_merge(meta)
                return result
            except Exception:
                canonical.rollback()
                rollback_complete = True
                raise
        except Exception as error:
            if state_saved:
                if commit_attempted or (prepared_logged and not rollback_complete):
                    meta["status"] = "uncertain"
                    meta["updated_at"] = iso_time()
                    self.save_meta(meta)
                elif prepared_logged:
                    aborted = dict(result or {
                        "merge_id": merge_id, "agent": agent,
                        "checkout_id": checkout_id,
                        "base_hash": meta.get("base_hash"),
                        "before_hash": meta.get("before_hash"),
                    })
                    aborted.update(status="aborted",
                                   error_type=type(error).__name__,
                                   timestamp=iso_time())
                    try:
                        append_log(self, aborted)
                    except Exception:
                        meta["status"] = "uncertain"
                        meta["updated_at"] = iso_time()
                        self.save_meta(meta)
                        raise
                    meta["status"] = "active"
                    meta["updated_at"] = iso_time()
                    self.save_meta(meta)
                else:
                    meta["status"] = "active"
                    meta["updated_at"] = iso_time()
                    self.save_meta(meta)
            raise
        finally:
            if canonical is not None:
                canonical.close()
            release_lock(self, agent, "@merge", internal=True)

    def recovery_required(self, meta):
        meta["recovery_attempted"] = True
        meta["updated_at"] = iso_time()
        self.save_meta(meta)
        return CoordinationError("agents.recovery_required",
                                 checkout=meta["checkout_id"])

    def recover(self, agent, checkout_id):
        meta = self.select_checkout(agent, checkout_id, active_only=False)
        if meta.get("status") not in ("merging", "uncertain"):
            raise CoordinationError("agents.checkout_inactive", checkout=checkout_id)
        lock = acquire_lock(self, agent, "@merge", ttl=3600,
                            reason="recover " + checkout_id, internal=True)
        canonical = None
        heartbeat = lambda: heartbeat_lock(self, agent, "@merge", internal=True)
        try:
            meta = self.select_checkout(agent, checkout_id, active_only=False)
            if meta.get("status") not in ("merging", "uncertain"):
                raise CoordinationError("agents.checkout_inactive",
                                        checkout=checkout_id)
            merge_id = meta.get("merge_id")
            if not merge_id:
                raise self.recovery_required(meta)
            events = read_log_events(self)
            related = [event for event in events
                       if event.get("merge_id") == merge_id]
            merged = next((event for event in reversed(related)
                           if event.get("status") == "merged"), None)
            prepared = next((event for event in reversed(related)
                             if event.get("status") == "prepared"), None)
            aborted = next((event for event in reversed(related)
                            if event.get("status") == "aborted"), None)
            canonical = sqlite3.connect(str(self.db_path), timeout=60,
                                        isolation_level=None)
            canonical.row_factory = sqlite3.Row
            canonical.execute("PRAGMA foreign_keys = ON")
            canonical.execute("PRAGMA busy_timeout = 60000")
            canonical.execute("BEGIN IMMEDIATE")
            current = take_snapshot(canonical, heartbeat=heartbeat)["hash"]
            if merged:
                valid_hash, expected_hash = log_hash_state(events)
                if not valid_hash or (expected_hash is not None
                                      and current != expected_hash):
                    raise self.recovery_required(meta)
                meta["status"] = "merged"
                meta["after_hash"] = merged.get("after_hash")
                meta.pop("recovery_attempted", None)
                meta["updated_at"] = iso_time()
                self.save_meta(meta)
                canonical.rollback()
                return {
                    "status": "recovered", "resolution": "merged",
                    "merge_id": merge_id, "checkout_id": checkout_id,
                    "event_id": merged["event_id"], "current_hash": current,
                }
            before = meta.get("before_hash")
            if current == before:
                source = prepared or {
                    "merge_id": merge_id, "agent": agent,
                    "checkout_id": checkout_id,
                    "base_hash": meta.get("base_hash"),
                    "before_hash": before,
                }
                payload = {key: value for key, value in source.items()
                           if key not in ("event_id", "previous_hash", "event_hash")}
                payload.update(status="aborted", reason="recovery_reset",
                               recovered=True, timestamp=iso_time())
                event = aborted or append_log(self, payload)
                meta["status"] = "active"
                for field in ("merge_id", "expected_after_hash", "after_hash",
                              "before_hash", "recovery_attempted"):
                    meta.pop(field, None)
                meta["updated_at"] = iso_time()
                self.save_meta(meta)
                canonical.rollback()
                return {
                    "status": "recovered", "resolution": "reset",
                    "merge_id": merge_id, "checkout_id": checkout_id,
                    "event_id": event["event_id"], "current_hash": current,
                }
            expected = meta.get("expected_after_hash")
            if prepared and expected and current == expected:
                payload = {key: value for key, value in prepared.items()
                           if key not in ("event_id", "previous_hash", "event_hash")}
                payload.update(status="merged", after_hash=current,
                               recovered=True, timestamp=iso_time())
                event = append_log(self, payload)
                meta["status"] = "merged"
                meta["after_hash"] = current
                meta.pop("recovery_attempted", None)
                meta["updated_at"] = iso_time()
                self.save_meta(meta)
                canonical.rollback()
                return {
                    "status": "recovered", "resolution": "merged",
                    "merge_id": merge_id, "checkout_id": checkout_id,
                    "event_id": event["event_id"], "current_hash": current,
                }
            raise self.recovery_required(meta)
        except Exception:
            if canonical is not None and canonical.in_transaction:
                canonical.rollback()
            raise
        finally:
            if canonical is not None:
                canonical.close()
            release_lock(self, agent, "@merge", internal=True)


def lock_path(coordination, resource):
    digest = hashlib.sha256(resource.encode("utf-8")).hexdigest()
    return coordination.root / "locks" / (digest + ".lock")


def owner_path(path):
    return path / "owner.json"


def read_owner(path):
    try:
        return read_json(owner_path(path))
    except (OSError, ValueError, TypeError):
        return None


def orphan_stale(path, now):
    if path is None:
        return False
    try:
        return path.stat().st_mtime + ORPHAN_TTL <= now
    except OSError:
        return False


def pid_alive(pid):
    pid = int(pid)
    if pid <= 0:
        return False
    if os.name == "nt":
        ctypes.set_last_error(0)
        handle = _KERNEL32.OpenProcess(0x00100000, False, pid)
        if handle:
            _KERNEL32.CloseHandle(handle)
            return True
        # ERROR_INVALID_PARAMETER means that the PID does not exist. On any
        # other error, keep the lock rather than risking a live-owner takeover.
        return ctypes.get_last_error() != 87
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except (PermissionError, OSError):
        return True


def owner_stale(owner, now=None, path=None):
    now = time.time() if now is None else now
    if not owner:
        return orphan_stale(path, now)
    try:
        if not pid_alive(owner["pid"]):
            return True
        return float(owner["heartbeat"]) + float(owner["ttl"]) <= now
    except (KeyError, TypeError, ValueError):
        return orphan_stale(path, now)


def public_owner(owner, now=None, recovered=False, path=None):
    result = dict(owner or {})
    result["stale"] = owner_stale(owner, now, path)
    result["orphan"] = not bool(owner)
    result["recovered"] = recovered
    return result


def _acquire_lock_once(coordination, agent, resource, ttl=900, reason="",
                       internal=False):
    validate_agent(agent)
    validate_resource(resource, internal=internal)
    ttl = validate_ttl(ttl)
    locks_root = coordination.root / "locks"
    locks_root.mkdir(parents=True, exist_ok=True)
    path = lock_path(coordination, resource)
    recovered = False
    for _attempt in range(2):
        try:
            path.mkdir()
            break
        except FileExistsError:
            owner = read_owner(path)
            if not owner_stale(owner, path=path):
                raise LockBusy("agents.lock_busy", resource=resource,
                               owner=(owner or {}).get("agent", "inconnu"))
            quarantine = locks_root / (path.name + ".stale-" + uuid.uuid4().hex)
            try:
                retry_file_operation(lambda: path.rename(quarantine))
            except OSError as error:
                raise LockBusy("agents.lock_busy", resource=resource,
                               owner=(owner or {}).get("agent", "inconnu")) from error
            shutil.rmtree(str(quarantine), ignore_errors=True)
            recovered = True
    else:
        raise LockBusy("agents.lock_busy", resource=resource, owner="inconnu")
    now = time.time()
    owner = {
        "agent": agent, "resource": resource, "pid": os.getpid(),
        "reason": reason, "ttl": ttl, "heartbeat": now,
        "created_at": iso_time(),
        "expires_at": iso_time(datetime.fromtimestamp(now + ttl, timezone.utc)),
    }
    try:
        write_json_atomic(owner_path(path), owner)
    except Exception:
        shutil.rmtree(str(path), ignore_errors=True)
        raise
    return public_owner(owner, recovered=recovered, path=path)


def acquire_lock(coordination, agent, resource, ttl=900, reason="",
                 internal=False, wait=None):
    """Acquire a lock, waiting only for internal cooperative merge locks."""
    if wait is None:
        wait = 60.0 if internal else 0.0
    wait = max(0.0, float(wait))
    deadline = time.monotonic() + wait
    while True:
        try:
            with registry_lock(coordination):
                return _acquire_lock_once(coordination, agent, resource, ttl,
                                          reason, internal)
        except LockBusy:
            if time.monotonic() >= deadline:
                raise
            time.sleep(0.05)


def _heartbeat_lock_unlocked(coordination, agent, resource, ttl=None,
                             internal=False):
    validate_agent(agent)
    validate_resource(resource, internal=internal)
    path = lock_path(coordination, resource)
    owner = read_owner(path)
    if not owner:
        raise CoordinationError("agents.lock_stale", resource=resource)
    if owner.get("agent") != agent:
        raise CoordinationError("agents.lock_owner", resource=resource)
    if owner_stale(owner, path=path):
        raise CoordinationError("agents.lock_stale", resource=resource)
    if ttl is not None:
        owner["ttl"] = validate_ttl(ttl)
    now = time.time()
    owner["heartbeat"] = now
    owner["expires_at"] = iso_time(
        datetime.fromtimestamp(now + float(owner["ttl"]), timezone.utc))
    write_json_atomic(owner_path(path), owner)
    return public_owner(owner, path=path)


def heartbeat_lock(coordination, agent, resource, ttl=None, internal=False):
    with registry_lock(coordination):
        return _heartbeat_lock_unlocked(coordination, agent, resource, ttl,
                                        internal)


def _release_lock_unlocked(coordination, agent, resource, internal=False):
    validate_agent(agent)
    validate_resource(resource, internal=internal)
    path = lock_path(coordination, resource)
    owner = read_owner(path)
    if not owner:
        return {"resource": resource, "released": False}
    if owner.get("agent") != agent:
        raise CoordinationError("agents.lock_owner", resource=resource)
    try:
        retry_file_operation(lambda: owner_path(path).unlink())
        retry_file_operation(lambda: path.rmdir())
    except FileNotFoundError:
        return {"resource": resource, "released": False}
    return {"resource": resource, "released": True, "agent": agent}


def release_lock(coordination, agent, resource, internal=False):
    with registry_lock(coordination):
        return _release_lock_unlocked(coordination, agent, resource, internal)


def _list_locks_unlocked(coordination):
    root = coordination.root / "locks"
    if not root.exists():
        return []
    now = time.time()
    locks = []
    for path in root.glob("*.lock"):
        if not path.is_dir():
            continue
        owner = read_owner(path)
        public = public_owner(owner, now, path=path)
        if not owner:
            public.update({"resource": "inconnu", "agent": "inconnu",
                           "path": str(path)})
        locks.append(public)
    return sorted(locks, key=lambda owner: (owner.get("resource", ""),
                                            owner.get("agent", "")))


def list_locks(coordination):
    with registry_lock(coordination):
        return _list_locks_unlocked(coordination)
