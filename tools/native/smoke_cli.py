#!/usr/bin/env python3
"""Validate CLI discovery and safety without starting a NetMate agent."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: smoke_cli.py <netmate-cli>")
    binary = str(Path(sys.argv[1]).resolve())
    with tempfile.TemporaryDirectory(prefix="netmate-cli-smoke-") as temporary:
        environment = dict(os.environ, NETMATE_DATA_DIR=temporary)

        def run(*arguments):
            return subprocess.run(
                [binary, *arguments],
                env=environment,
                capture_output=True,
                text=True,
                timeout=20,
            )

        schema = run("schema", "--json")
        if schema.returncode:
            raise RuntimeError(schema.stderr)
        document = json.loads(schema.stdout)
        if document["ok"] is not True or document["data"]["schemaVersion"] != 1:
            raise AssertionError("invalid CLI schema response")
        commands = {item["name"] for item in document["data"]["commands"]["subcommands"]}
        if not {"status", "doctor", "account", "wifi", "logs", "agent", "update"}.issubset(commands):
            raise AssertionError(f"CLI command missing from schema: {commands}")

        status = run("status", "--json")
        if status.returncode or json.loads(status.stdout)["data"]["running"]:
            raise AssertionError("offline status did not report a stopped agent")

        clear = run("logs", "clear", "--json")
        if clear.returncode != 4:
            raise AssertionError(f"non-interactive log clear was not blocked: {clear.stderr}")
        error = json.loads(clear.stderr)
        if error["error"]["code"] != "CONFIRMATION_REQUIRED":
            raise AssertionError(f"unexpected confirmation error: {error}")

        network_setting = run("settings", "set", "autoReconnect", "false", "--json")
        if network_setting.returncode != 4:
            raise AssertionError(f"network setting was not protected: {network_setting.stderr}")
        if json.loads(network_setting.stderr)["error"]["code"] != "CONFIRMATION_REQUIRED":
            raise AssertionError("network setting returned the wrong confirmation error")

        prompt_result = run("account", "add", "--username", "student", "--json")
        if prompt_result.returncode != 3:
            raise AssertionError(f"offline account creation did not require the background: {prompt_result.stderr}")
        error = json.loads(prompt_result.stderr)
        if error["error"]["code"] != "BACKEND_UNAVAILABLE":
            raise AssertionError(f"unexpected offline account creation error: {error}")

        marker = "cli-smoke-secret-value"
        plain = run("account", "add", "--username", "student", "--password", marker, "--json")
        if plain.returncode == 0 or marker in plain.stdout + plain.stderr:
            raise AssertionError("CLI accepted or exposed a command-line password")

        print("CLI schema, offline status, confirmation and credential guards passed")


if __name__ == "__main__":
    main()
