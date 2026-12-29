#!/usr/bin/env python3
"""Coordinate cooperative genesearch agents on local working copies.

Usage: python agents.py <base.db> <command> [options]
Commands: checkout, status, merge, abandon, recover, lock, locks,
verify-log, repair-log.
Stdlib only; no external service is contacted.
"""
import argparse
import json
import sqlite3
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import i18n  # noqa: E402
from i18n import tr  # noqa: E402
from coordination import (  # noqa: E402
    Coordination, CoordinationError, acquire_lock, heartbeat_lock,
    list_locks, release_lock, repair_log, verify_log,
)


def build_parser():
    parser = argparse.ArgumentParser(
        prog="agents.py", description=tr("agents.description"),
        allow_abbrev=False)
    parser.add_argument("db", type=Path)
    commands = parser.add_subparsers(dest="command", required=True)

    checkout = commands.add_parser("checkout")
    checkout.add_argument("agent")

    status = commands.add_parser("status")
    status.add_argument("agent")
    status.add_argument("--checkout")

    merge = commands.add_parser("merge")
    merge.add_argument("agent")
    merge.add_argument("--checkout")
    merge.add_argument("--essai", action="store_true")
    merge.add_argument("--backup", type=Path)

    abandon = commands.add_parser("abandon")
    abandon.add_argument("agent")
    abandon.add_argument("checkout")
    abandon.add_argument("--forcer", action="store_true")

    recover = commands.add_parser("recover")
    recover.add_argument("agent")
    recover.add_argument("checkout")

    lock = commands.add_parser("lock")
    lock_commands = lock.add_subparsers(dest="lock_command", required=True)
    for name in ("acquire", "heartbeat", "release"):
        sub = lock_commands.add_parser(name)
        sub.add_argument("agent")
        sub.add_argument("resource")
        if name in ("acquire", "heartbeat"):
            sub.add_argument("--ttl", type=int)
        if name == "acquire":
            sub.add_argument("--reason", default="")

    commands.add_parser("locks")
    commands.add_parser("verify-log")
    repair = commands.add_parser("repair-log")
    repair.add_argument("--accepter-reparation", action="store_true")
    repair.add_argument("--backup", type=Path)
    return parser


def print_json(value):
    print(json.dumps(value, ensure_ascii=False, sort_keys=True))


def show_checkout(result, as_json):
    if as_json:
        print_json(result)
    else:
        print(tr("agents.checkout_done", agent=result["agent"],
                 checkout=result["checkout_id"], work=result["work_path"]))


def show_status(result, as_json):
    if as_json:
        print_json(result)
        return
    if not result["checkouts"]:
        print(tr("agents.status_empty", agent=result["agent"]))
    for meta in result["checkouts"]:
        print(tr("agents.status_item", checkout=meta["checkout_id"],
                 status=meta["status"], work=meta["work_path"]))


def show_merge(result, as_json):
    if as_json:
        print_json(result)
        return
    counts = result["counts"]
    if result["status"] == "conflict":
        print(tr("agents.merge_conflict", count=len(result["conflicts"])),
              file=sys.stderr)
        for conflict in result["conflicts"]:
            print(tr("agents.conflict_item", table=conflict["table"],
                     key=conflict["key"], reason=conflict["reason"]),
                  file=sys.stderr)
    elif result["status"] == "dry-run":
        print(tr("agents.merge_dry_run", inserted=counts["insert"],
                 updated=counts["update"], deleted=counts["delete"],
                 conflicts=len(result["conflicts"])))
    else:
        print(tr("agents.merge_done", merge=result["merge_id"],
                 inserted=counts["insert"], updated=counts["update"],
                 deleted=counts["delete"], backup=result["backup"]))


def show_lock(result, as_json, action):
    if as_json:
        print_json(result)
        return
    if action == "release":
        print(tr("agents.lock_released", resource=result["resource"],
                 released=result["released"]))
    else:
        print(tr("agents.lock_" + action, resource=result["resource"],
                 agent=result["agent"], expires=result["expires_at"]))


def main(argv=None):
    args = i18n.init(list(sys.argv[1:] if argv is None else argv))
    as_json = "--json" in args
    args = [argument for argument in args if argument != "--json"]
    namespace = build_parser().parse_args(args)
    try:
        coordination = Coordination(namespace.db)
        command = namespace.command
        if command == "checkout":
            result = coordination.checkout(namespace.agent)
            show_checkout(result, as_json)
            return 0
        if command == "status":
            show_status(coordination.status(namespace.agent, namespace.checkout),
                        as_json)
            return 0
        if command == "merge":
            result = coordination.merge(
                namespace.agent, checkout_id=namespace.checkout,
                dry_run=namespace.essai, backup_path=namespace.backup)
            show_merge(result, as_json)
            return 3 if result["status"] == "conflict" else 0
        if command == "recover":
            result = coordination.recover(namespace.agent, namespace.checkout)
            if as_json:
                print_json(result)
            else:
                print(tr("agents.recovered", checkout=result["checkout_id"],
                         resolution=result["resolution"]))
            return 0
        if command == "abandon":
            result = coordination.abandon(namespace.agent, namespace.checkout,
                                          force=namespace.forcer)
            if as_json:
                print_json(result)
            else:
                print(tr("agents.abandoned", checkout=result["checkout_id"]))
            return 0
        if command == "lock":
            if namespace.lock_command == "acquire":
                result = acquire_lock(
                    coordination, namespace.agent, namespace.resource,
                    ttl=namespace.ttl if namespace.ttl is not None else 900,
                    reason=namespace.reason)
            elif namespace.lock_command == "heartbeat":
                result = heartbeat_lock(
                    coordination, namespace.agent, namespace.resource,
                    ttl=namespace.ttl)
            else:
                result = release_lock(
                    coordination, namespace.agent, namespace.resource)
            show_lock(result, as_json, namespace.lock_command)
            return 0
        if command == "locks":
            result = list_locks(coordination)
            if as_json:
                print_json(result)
            elif not result:
                print(tr("agents.locks_empty"))
            else:
                for owner in result:
                    print(tr("agents.lock_item", resource=owner.get("resource", ""),
                             agent=owner.get("agent", ""),
                             expires=owner.get("expires_at", ""),
                             stale=owner.get("stale", False)))
            return 0
        if command == "verify-log":
            result = verify_log(coordination)
            if as_json:
                print_json(result)
            else:
                print(tr("agents.log_ok", events=result["events"]))
            return 0
        if command == "repair-log":
            result = repair_log(
                coordination, accepted=namespace.accepter_reparation,
                backup_path=namespace.backup)
            if as_json:
                print_json(result)
            elif result.get("repaired"):
                print(tr("agents.log_repaired", events=result["events"],
                         backup=result["backup"]))
            else:
                print(tr("agents.log_ok", events=result["events"]))
            return 0
        return 2
    except CoordinationError as error:
        message = tr(error.key, **error.values)
        if as_json:
            print_json({"status": "error", "code": error.key, "error": message})
        else:
            print(message, file=sys.stderr)
        return 1
    except (sqlite3.Error, OSError, ValueError, KeyError) as error:
        message = tr("agents.error", error=str(error))
        if as_json:
            print_json({"status": "error", "code": "agents.error", "error": message})
        else:
            print(message, file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
