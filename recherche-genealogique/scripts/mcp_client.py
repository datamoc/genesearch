#!/usr/bin/env python3
"""Optional, read-only stdio MCP client for genealogy resources.

Usage:
  python mcp_client.py [--config FILE] list
  python mcp_client.py [--config FILE] tools SERVER
  python mcp_client.py [--config FILE] call SERVER TOOL [--args JSON]
                       --accepter-lecture [--timeout SECONDS]

The default configuration is ../mcp.servers.json (local, gitignored). Copy
../mcp.servers.example.json, review the server source and enable it explicitly.
No family database, document or credential is read by this client. Tool
arguments are supplied by the caller and checked against a sensitive-key
deny-list. `call` requires both allow_calls in the local configuration and
--accepter-lecture. This is a client-side guard, not a sandbox: review the
server before connecting it.

Stdlib only; no live server is contacted by the test suite.
"""
import fnmatch
import json
import os
import queue
import re
import subprocess
import sys
import threading
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import i18n  # noqa: E402
from i18n import tr  # noqa: E402

DEFAULT_CONFIG = Path(__file__).parent.parent / "mcp.servers.json"
ENV_REFERENCE = re.compile(r"^\$\{([A-Za-z_][A-Za-z0-9_]*)\}$")
SECRET_MARKERS = ("key", "token", "secret", "password", "authorization", "app_id")
DEFAULT_SENSITIVE_KEYS = frozenset({
    "address", "authorization", "document", "email", "family", "file",
    "filename", "gedcom", "media", "notes", "note", "password", "payload",
    "phone", "private", "secret", "token", "tree",
})
OPERATION_KEYS = ("operation", "op", "action", "method")
WRITE_MARKERS = (
    "publish", "write", "create", "update", "delete", "merge", "edit",
    "contribute", "upload", "send", "remove", "append",
)


class McpError(Exception):
    """A configuration, transport or read-only policy error."""


def _is_secret_name(name):
    lowered = name.lower()
    return any(marker in lowered for marker in SECRET_MARKERS)


def resolve_env(value, key=""):
    """Resolve ${VAR} without printing or storing the resulting secret."""
    if isinstance(value, dict):
        return {k: resolve_env(v, k) for k, v in value.items()}
    if not isinstance(value, str):
        return value
    match = ENV_REFERENCE.fullmatch(value)
    if match:
        variable = match.group(1)
        if variable not in os.environ:
            raise McpError(tr("mcp.err_env_missing", variable=variable))
        return os.environ[variable]
    if "${" in value:
        raise McpError(tr("mcp.err_env_syntax", key=key))
    if _is_secret_name(key):
        raise McpError(tr("mcp.err_secret_literal", key=key))
    return value


def load_config(path):
    try:
        data = json.loads(Path(path).read_text(encoding="utf-8"))
    except FileNotFoundError:
        raise McpError(tr("mcp.err_config_missing", path=str(path)))
    except json.JSONDecodeError as error:
        raise McpError(tr("mcp.err_config_json", error=str(error)))
    if not isinstance(data, dict) or not isinstance(data.get("servers"), dict):
        raise McpError(tr("mcp.err_config_shape"))
    if not all(isinstance(config, dict) for config in data["servers"].values()):
        raise McpError(tr("mcp.err_config_shape"))
    return data


def get_server(data, name):
    config = data["servers"].get(name)
    if not isinstance(config, dict):
        raise McpError(tr("mcp.err_server_unknown", server=name))
    if not config.get("enabled", False):
        raise McpError(tr("mcp.err_server_disabled", server=name))
    if not isinstance(config.get("command"), str) or not config["command"].strip():
        raise McpError(tr("mcp.err_command", server=name))
    args = config.get("args", [])
    if not isinstance(args, list) or not all(isinstance(arg, str) for arg in args):
        raise McpError(tr("mcp.err_args", server=name))
    if not config.get("read_only", True):
        raise McpError(tr("mcp.err_not_read_only", server=name))
    if not isinstance(config.get("env", {}), dict):
        raise McpError(tr("mcp.err_env_shape", server=name))
    return config


def _find_sensitive(value, sensitive_keys, key=""):
    if key.lower() in sensitive_keys:
        return key
    if isinstance(value, dict):
        for child_key, child in value.items():
            found = _find_sensitive(child, sensitive_keys, str(child_key))
            if found:
                return found
    elif isinstance(value, list):
        for child in value:
            found = _find_sensitive(child, sensitive_keys)
            if found:
                return found
    return None


def _find_write_operation(value, key=""):
    """Find a write-shaped operation even when nested in meta-tool params."""
    if key in OPERATION_KEYS and isinstance(value, str):
        if any(marker in value.lower() for marker in WRITE_MARKERS):
            return value
    if isinstance(value, dict):
        for child_key, child in value.items():
            found = _find_write_operation(child, str(child_key))
            if found:
                return found
    elif isinstance(value, list):
        for child in value:
            found = _find_write_operation(child)
            if found:
                return found
    return None


def validate_call(config, tool, arguments):
    """Enforce the local read-only policy before starting or calling a server."""
    if not config.get("allow_calls", False):
        raise McpError(tr("mcp.err_calls_disabled"))
    allowed_tools = config.get("allowed_tools", [])
    if not isinstance(allowed_tools, list) or not any(
            fnmatch.fnmatchcase(tool, pattern) for pattern in allowed_tools
            if isinstance(pattern, str)):
        raise McpError(tr("mcp.err_tool_denied", tool=tool))
    if any(marker in tool.lower() for marker in WRITE_MARKERS):
        raise McpError(tr("mcp.err_write_tool", tool=tool))
    sensitive = frozenset(
        key.lower() for key in config.get("sensitive_keys", DEFAULT_SENSITIVE_KEYS)
    )
    found = _find_sensitive(arguments, sensitive)
    if found:
        raise McpError(tr("mcp.err_sensitive_arg", key=found))
    write_operation = _find_write_operation(arguments)
    if write_operation:
        raise McpError(tr("mcp.err_write_operation", operation=write_operation))
    meta_tools = config.get("meta_tools", [])
    if tool in meta_tools:
        operation = next((arguments.get(key) for key in OPERATION_KEYS
                          if isinstance(arguments.get(key), str)), None)
        read_operations = config.get("read_operations", [])
        if not operation or operation not in read_operations:
            raise McpError(tr("mcp.err_operation_denied", operation=operation or "?"))
        if any(marker in operation.lower() for marker in WRITE_MARKERS):
            raise McpError(tr("mcp.err_write_operation", operation=operation))


class StdioMcpClient:
    """Small newline-delimited JSON-RPC client for one stdio MCP server."""

    def __init__(self, name, config, protocol_version="2025-03-26", timeout=20):
        self.name = name
        self.config = config
        self.protocol_version = protocol_version
        self.timeout = timeout
        self.process = None
        self.messages = queue.Queue()
        self.stderr_lines = []
        self.next_id = 0
        self.threads = []

    def __enter__(self):
        try:
            self.start()
            self.initialize()
            return self
        except Exception:
            self.close()
            raise

    def __exit__(self, exc_type, exc_value, traceback):
        self.close()

    def start(self):
        command = [self.config["command"], *self.config.get("args", [])]
        env = os.environ.copy()
        env.update(resolve_env(self.config.get("env", {})))
        try:
            self.process = subprocess.Popen(
                command,
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
                encoding="utf-8",
                errors="replace",
                bufsize=1,
                env=env,
                shell=False,
            )
        except (OSError, subprocess.SubprocessError) as error:
            raise McpError(tr("mcp.err_start", server=self.name, error=str(error)))
        self.threads = [
            threading.Thread(target=self._read_stdout, daemon=True),
            threading.Thread(target=self._read_stderr, daemon=True),
        ]
        for thread in self.threads:
            thread.start()

    def _read_stdout(self):
        try:
            for line in self.process.stdout:
                self.messages.put(line)
        finally:
            self.messages.put(None)

    def _read_stderr(self):
        try:
            for line in self.process.stderr:
                if len(self.stderr_lines) < 100:
                    self.stderr_lines.append(line.rstrip())
        except (OSError, ValueError):
            pass

    def _send(self, message):
        try:
            self.process.stdin.write(
                json.dumps(message, ensure_ascii=False, separators=(",", ":")) + "\n")
            self.process.stdin.flush()
        except (OSError, ValueError, BrokenPipeError) as error:
            raise McpError(tr("mcp.err_send", server=self.name, error=str(error)))

    def request(self, method, params=None):
        self.next_id += 1
        request_id = self.next_id
        message = {"jsonrpc": "2.0", "id": request_id, "method": method}
        if params is not None:
            message["params"] = params
        self._send(message)
        deadline = time.monotonic() + self.timeout
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise McpError(tr("mcp.err_timeout", server=self.name, method=method))
            try:
                line = self.messages.get(timeout=remaining)
            except queue.Empty:
                raise McpError(tr("mcp.err_timeout", server=self.name, method=method))
            if line is None:
                detail = " | ".join(self.stderr_lines[-3:])
                raise McpError(tr("mcp.err_closed", server=self.name, detail=detail))
            if not line.strip():
                continue
            try:
                response = json.loads(line)
            except json.JSONDecodeError:
                continue  # a server log line is not a JSON-RPC response
            if not isinstance(response, dict):
                raise McpError(tr("mcp.err_response_shape"))
            if response.get("id") != request_id:
                # Notifications are safe to ignore. Unexpected server requests
                # are not answered: this client has no sampling or write capability.
                if "method" not in response:
                    continue
                raise McpError(tr("mcp.err_unexpected_request", method=response.get("method")))
            if "error" in response:
                raise McpError(tr("mcp.err_rpc", error=json.dumps(
                    response["error"], ensure_ascii=False)))
            return response.get("result", {})

    def initialize(self):
        result = self.request("initialize", {
            "protocolVersion": self.protocol_version,
            "capabilities": {},
            "clientInfo": {"name": "genesearch-mcp-client", "version": "0.1.0"},
        })
        self.protocol_version = result.get("protocolVersion", self.protocol_version)
        self._send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def list_tools(self):
        result = self.request("tools/list", {})
        tools = result.get("tools", [])
        if not isinstance(tools, list):
            raise McpError(tr("mcp.err_tools_shape"))
        return tools

    def call_tool(self, tool, arguments):
        return self.request("tools/call", {"name": tool, "arguments": arguments})

    def close(self):
        process = self.process
        if process is None:
            return
        try:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=2)
        except (OSError, subprocess.SubprocessError):
            pass
        for stream in (process.stdin, process.stdout, process.stderr):
            try:
                stream.close()
            except (OSError, ValueError):
                pass
        for thread in self.threads:
            thread.join(timeout=0.5)
        self.process = None


def parse_args(argv):
    args = i18n.init(argv)
    config_path = DEFAULT_CONFIG
    timeout = 20.0
    accept_read = False
    json_args = None
    positional = []
    i = 0
    while i < len(args):
        arg = args[i]
        if arg in ("-h", "--help"):
            return {"help": True}
        if arg == "--config" and i + 1 < len(args):
            config_path = Path(args[i + 1])
            i += 2
        elif arg == "--timeout" and i + 1 < len(args):
            try:
                timeout = float(args[i + 1])
            except ValueError:
                raise McpError(tr("mcp.err_timeout_value"))
            if timeout <= 0:
                raise McpError(tr("mcp.err_timeout_value"))
            i += 2
        elif arg in ("--accepter-lecture", "--accept-read"):
            accept_read = True
            i += 1
        elif arg == "--args" and i + 1 < len(args):
            try:
                json_args = json.loads(args[i + 1])
            except json.JSONDecodeError as error:
                raise McpError(tr("mcp.err_args_json", error=str(error)))
            if not isinstance(json_args, dict):
                raise McpError(tr("mcp.err_args_object"))
            i += 2
        elif arg.startswith("--"):
            raise McpError(tr("mcp.err_option", option=arg))
        else:
            positional.append(arg)
            i += 1
    return {
        "help": False,
        "config": config_path,
        "timeout": timeout,
        "accept_read": accept_read,
        "args": json_args or {},
        "positional": positional,
    }


def main():
    try:
        options = parse_args(sys.argv[1:])
    except McpError as error:
        print(str(error), file=sys.stderr)
        return 2
    if options["help"] or not options["positional"]:
        print(__doc__)
        return 0 if options["help"] else 2
    command, *rest = options["positional"]
    try:
        data = load_config(options["config"])
        if command == "list":
            for name, config in data["servers"].items():
                print(json.dumps({
                    "server": name,
                    "enabled": bool(config.get("enabled", False)),
                    "read_only": bool(config.get("read_only", True)),
                    "allow_calls": bool(config.get("allow_calls", False)),
                    "command": config.get("command", ""),
                }, ensure_ascii=False))
            return 0
        if command not in ("tools", "call") or not rest:
            raise McpError(tr("mcp.err_usage"))
        server_name = rest[0]
        config = get_server(data, server_name)
        if command == "call":
            if len(rest) != 2:
                raise McpError(tr("mcp.err_usage"))
            if not options["accept_read"]:
                raise McpError(tr("mcp.err_accept_required"))
            tool = rest[1]
            validate_call(config, tool, options["args"])
        else:
            if len(rest) != 1:
                raise McpError(tr("mcp.err_usage"))
            tool = None
        with StdioMcpClient(
                server_name, config,
                protocol_version=data.get("protocolVersion", "2025-03-26"),
                timeout=options["timeout"]) as client:
            tools = client.list_tools()
            if command == "tools":
                print(json.dumps(tools, ensure_ascii=False, indent=2))
                return 0
            if not any(isinstance(item, dict) and item.get("name") == tool
                       for item in tools):
                raise McpError(tr("mcp.err_tool_unknown", tool=tool))
            result = client.call_tool(tool, options["args"])
            print(json.dumps(result, ensure_ascii=False, indent=2))
            return 0
    except (McpError, OSError, subprocess.SubprocessError) as error:
        print(tr("mcp.error", error=str(error)), file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
