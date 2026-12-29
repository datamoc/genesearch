#!/usr/bin/env python3
"""Offline tests for the optional read-only MCP client."""
import json
import os
import subprocess
import sys
import tempfile
import textwrap
from pathlib import Path

SCRIPTS = Path(__file__).parent
CLIENT = SCRIPTS / "mcp_client.py"

FAKE_SERVER = r'''
import json
import os
import sys


def send(value):
    sys.stdout.write(json.dumps(value, ensure_ascii=False) + "\n")
    sys.stdout.flush()


for line in sys.stdin:
    message = json.loads(line)
    method = message.get("method")
    if method == "initialize":
        send({"jsonrpc": "2.0", "id": message["id"], "result": {
            "protocolVersion": "2025-03-26", "capabilities": {},
            "serverInfo": {"name": "fake", "version": "1"}}})
    elif method == "notifications/initialized":
        continue
    elif method == "tools/list":
        send({"jsonrpc": "2.0", "id": message["id"], "result": {"tools": [
            {"name": "search", "description": "fake search"},
            {"name": "execute", "description": "fake meta tool"},
            {"name": "publish", "description": "must be denied"}
        ]}})
    elif method == "tools/call":
        params = message.get("params", {})
        name = params.get("name")
        arguments = params.get("arguments", {})
        send({"jsonrpc": "2.0", "id": message["id"], "result": {
            "tool": name,
            "operation": arguments.get("operation"),
            "arguments": arguments,
            "token_present": bool(os.environ.get("FAKE_TOKEN"))
        }})
'''


def run_client(config, *args, env=None, timeout=10):
    environment = os.environ.copy()
    environment["PYTHONIOENCODING"] = "utf-8"
    if env:
        environment.update(env)
    return subprocess.run(
        [sys.executable, str(CLIENT), "--lang", "fr", "--config", str(config), *map(str, args)],
        capture_output=True, text=True, timeout=timeout, env=environment,
    )


def write_config(directory, fake_server, **overrides):
    config = {
        "protocolVersion": "2025-03-26",
        "servers": {
            "fake": {
                "enabled": True,
                "command": sys.executable,
                "args": [str(fake_server)],
                "env": {"FAKE_TOKEN": "${FAKE_TOKEN}"},
                "read_only": True,
                "allow_calls": True,
                "allowed_tools": ["search", "execute"],
                "meta_tools": ["execute"],
                "read_operations": ["get_profile", "search_person"],
            }
        },
    }
    config["servers"]["fake"].update(overrides)
    path = Path(directory) / "config.json"
    path.write_text(json.dumps(config), encoding="utf-8")
    return path


def make_fake(directory):
    path = Path(directory) / "fake_mcp.py"
    path.write_text(textwrap.dedent(FAKE_SERVER), encoding="utf-8")
    return path


def test_tools_list_and_read_call():
    with tempfile.TemporaryDirectory() as directory:
        fake = make_fake(directory)
        config = write_config(directory, fake)
        result = run_client(config, "tools", "fake", env={"FAKE_TOKEN": "test"})
        assert result.returncode == 0, result.stderr
        tools = json.loads(result.stdout)
        assert {tool["name"] for tool in tools} == {"search", "execute", "publish"}
        result = run_client(
            config, "call", "fake", "execute", "--accepter-lecture",
            "--args", json.dumps({"operation": "get_profile", "params": {"id": "I1"}}),
            env={"FAKE_TOKEN": "test"},
        )
        assert result.returncode == 0, result.stderr
        payload = json.loads(result.stdout)
        assert payload["operation"] == "get_profile"
        assert payload["arguments"]["params"]["id"] == "I1"
        assert payload["token_present"] is True
    print("  OK MCP tools list and read call")


def test_call_requires_double_opt_in():
    with tempfile.TemporaryDirectory() as directory:
        fake = make_fake(directory)
        config = write_config(directory, fake, allow_calls=False)
        result = run_client(config, "call", "fake", "search", "--accepter-lecture",
                            "--args", '{"query":"Jean"}', env={"FAKE_TOKEN": "test"})
        assert result.returncode == 1
        config = write_config(directory, fake, allow_calls=True)
        result = run_client(config, "call", "fake", "search",
                            "--args", '{"query":"Jean"}', env={"FAKE_TOKEN": "test"})
        assert result.returncode == 1
    print("  OK MCP call requires configuration and explicit consent")


def test_write_and_sensitive_arguments_are_denied():
    with tempfile.TemporaryDirectory() as directory:
        fake = make_fake(directory)
        config = write_config(directory, fake)
        cases = [
            ("execute", {"operation": "publish", "params": {}}),
            ("publish", {}),
            ("execute", {"operation": "get_profile", "params": {"notes": "private"}}),
            ("execute", {"operation": "get_profile", "params": {"action": "delete"}}),
        ]
        for tool, arguments in cases:
            result = run_client(config, "call", "fake", tool, "--accepter-lecture",
                                "--args", json.dumps(arguments), env={"FAKE_TOKEN": "test"})
            assert result.returncode == 1, (tool, arguments, result.stdout, result.stderr)
    print("  OK MCP write and sensitive arguments are denied")


def test_config_and_environment_validation():
    with tempfile.TemporaryDirectory() as directory:
        fake = make_fake(directory)
        config = write_config(directory, fake, enabled=False)
        result = run_client(config, "tools", "fake", env={"FAKE_TOKEN": "test"})
        assert result.returncode == 1
        config = write_config(directory, fake)
        environment = os.environ.copy()
        environment.pop("FAKE_TOKEN", None)
        result = subprocess.run(
            [sys.executable, str(CLIENT), "--config", str(config), "tools", "fake"],
            capture_output=True, text=True, timeout=10, env=environment,
        )
        assert result.returncode == 1
        config = write_config(directory, fake, env={"FAKE_TOKEN": "literal-secret"})
        result = run_client(config, "tools", "fake", env={"FAKE_TOKEN": "test"})
        assert result.returncode == 1
    print("  OK MCP config and environment validation")


def test_example_is_disabled_and_contains_no_secret():
    example = SCRIPTS.parent / "mcp.servers.example.json"
    data = json.loads(example.read_text(encoding="utf-8"))
    server = data["servers"]["wikitree-public"]
    assert server["enabled"] is False
    assert server["allow_calls"] is False
    assert server["read_only"] is True
    assert server["env"]["WIKITREE_APP_ID"] == "${WIKITREE_APP_ID}"
    print("  OK MCP example is disabled and secret-free")


def main():
    print("Tests client MCP hors ligne")
    print("=" * 50)
    tests = [
        test_tools_list_and_read_call,
        test_call_requires_double_opt_in,
        test_write_and_sensitive_arguments_are_denied,
        test_config_and_environment_validation,
        test_example_is_disabled_and_contains_no_secret,
    ]
    failed = 0
    for test in tests:
        try:
            test()
        except (AssertionError, subprocess.TimeoutExpired, json.JSONDecodeError) as error:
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
