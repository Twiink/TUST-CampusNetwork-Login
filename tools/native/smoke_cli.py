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
                encoding="utf-8",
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

        schema_text = run("schema")
        if schema_text.returncode or "\ufffd" in schema_text.stdout or schema_text.stdout.count("\n") < 10:
            raise AssertionError("CLI text output corrupted newlines or emitted replacement characters")

        status = run("status", "--json")
        if status.returncode or json.loads(status.stdout)["data"]["running"]:
            raise AssertionError("offline status did not report a stopped agent")

        clear = run("logs", "clear", "--json")
        if clear.returncode != 4:
            raise AssertionError(f"non-interactive log clear was not blocked: {clear.stderr}")
        error = json.loads(clear.stderr)
        if error["error"]["code"] != "CONFIRMATION_REQUIRED":
            raise AssertionError(f"unexpected confirmation error: {error}")

        for guarded_setting in ("autoReconnect", "autoLaunch"):
            guarded = run("settings", "set", guarded_setting, "false", "--json")
            if guarded.returncode != 4:
                raise AssertionError(f"setting {guarded_setting} was not protected: {guarded.stderr}")
            if json.loads(guarded.stderr)["error"]["code"] != "CONFIRMATION_REQUIRED":
                raise AssertionError(f"setting {guarded_setting} returned the wrong confirmation error")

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
