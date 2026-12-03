#!/usr/bin/env python3
"""macOS runtime smoke test. Uses disposable data, never the user's Telar DB.

Requires `cargo build --workspace --all-targets --locked` first.
Hidden windows test PTY/state/persistence, not visual correctness or performance.
"""
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def run(env):
    result = subprocess.run(
        [str(ROOT / "target/debug/telar")],
        cwd=ROOT,
        env=env,
        text=True,
        capture_output=True,
        timeout=30,
        check=True,
    )
    assert "command_buffer_empty=true" in result.stdout, "Uncleared command draft"
    assert "Review" in result.stdout, "Missing reopened workspace"
    assert not (Path(env["TELAR_DATA_DIR"]) / "telar.sock").exists(), "Leaked socket"
    return result.stdout


def terminal_records(db):
    with sqlite3.connect(db) as conn:
        assert conn.execute("PRAGMA integrity_check").fetchone()[0] == "ok"
        assert not conn.execute("PRAGMA foreign_key_check").fetchall()
        return conn.execute(
            "SELECT id,workspace_id,home,cwd,name FROM terminals ORDER BY id"
        ).fetchall()


def main():
    # Keep Unix socket paths short even on macOS with a long default TMPDIR.
    with tempfile.TemporaryDirectory(prefix="telar-smoke-", dir="/tmp") as directory:
        env = dict(os.environ)
        env.pop("TELAR_AUTORUN", None)
        env.pop("TELAR_PRINT_CONFIG", None)
        env.update(
            TELAR_DATA_DIR=directory,
            TELAR_TEST_HIDDEN="1",
            TELAR_DEBUG_OPS="split,input:echo review-smoke-ok,new_ws:Review,close,reopen:Review",
            TELAR_DUMP_AFTER="6500",
        )
        first = run(env)
        assert "| review-smoke-ok" in first, "Composer command did not execute in PTY"
        db = Path(directory) / "telar.db"
        before = terminal_records(db)
        assert len(before) == 3, "Expected split terminals and reopened workspace terminal"
        env.pop("TELAR_DEBUG_OPS")
        env["TELAR_DUMP_AFTER"] = "2500"
        run(env)
        assert terminal_records(db) == before, "Terminal records changed after restart"
    print("PASS: composer, split, close/reopen, restart, socket cleanup and SQLite integrity")


if __name__ == "__main__":
    main()
