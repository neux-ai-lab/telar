#!/usr/bin/env python3
"""macOS runtime smoke test. Uses disposable data, never the user's Telar DB.

Requires `cargo build --workspace --bins --locked` first.
Hidden windows test PTY/state/persistence, not visual correctness or performance.
"""
import json
import os
import queue
import secrets
import threading
from pathlib import Path
import sqlite3
import socket
import time
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def run(env, check_singleton=False):
    process = subprocess.Popen(
        [str(ROOT / "target/debug/telar")], cwd=ROOT, env=env,
        text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    )
    try:
        if check_singleton:
            deadline = time.monotonic() + 10
            while not (Path(env["TELAR_DATA_DIR"]) / "telar.sock.lock").exists():
                assert process.poll() is None, "Primary app exited before binding socket"
                assert time.monotonic() < deadline, "App startup timed out"
                time.sleep(0.01)
            while True:
                probe = socket.socket(socket.AF_UNIX)
                try:
                    probe.connect(str(Path(env["TELAR_DATA_DIR"]) / "telar.sock"))
                    break
                except (ConnectionRefusedError, FileNotFoundError):
                    assert process.poll() is None, "Primary app exited during startup"
                    assert time.monotonic() < deadline, "Listener startup timed out"
                    time.sleep(0.01)
                finally:
                    probe.close()
            duplicate_env = dict(env, TELAR_DUMP_AFTER="100")
            duplicate_env.pop("TELAR_DEBUG_OPS", None)
            duplicate = subprocess.run(
                [str(ROOT / "target/debug/telar")], cwd=ROOT, env=duplicate_env,
                text=True, capture_output=True, timeout=5,
            )
            assert duplicate.returncode != 0, "Duplicate instance was allowed to open data"
            assert "another Telar instance" in duplicate.stderr, "Unexpected duplicate failure"
        stdout, stderr = process.communicate(timeout=30)
        assert process.returncode == 0, stderr
        assert "command_buffer_empty=true" in stdout, "Uncleared command draft"
        assert "Review" in stdout, "Missing reopened workspace"
        assert not (Path(env["TELAR_DATA_DIR"]) / "telar.sock").exists(), "Leaked socket"
        return stdout
    finally:
        if process.poll() is None:
            process.kill()
            process.communicate(timeout=5)


def terminal_records(db):
    with sqlite3.connect(db) as conn:
        assert conn.execute("PRAGMA integrity_check").fetchone()[0] == "ok"
        assert not conn.execute("PRAGMA foreign_key_check").fetchall()
        return conn.execute(
            "SELECT id,workspace_id,home,cwd,name FROM terminals ORDER BY id"
        ).fetchall()


def check_history_and_integration(db, data_dir):
    with sqlite3.connect(db) as conn:
        rows = conn.execute("SELECT command, exit FROM command_history").fetchall()
    submitted = [r for r in rows if r[0].endswith("echo review-smoke-ok")]
    assert submitted, f"Composer command missing from history: {rows}"
    shell = Path(os.environ.get("SHELL", "")).name
    states = sorted((data_dir / "sessions").glob("*.state"))
    if shell in ("zsh", "bash"):
        assert states, "Shell integration wrote no session state"
        for state in states:
            assert state.stat().st_mode & 0o777 == 0o600, f"{state} is not private"
        assert submitted[0][1] == 0, f"Exit status not recorded from shell integration: {rows}"


def check_composer_autosuggestion():
    with tempfile.TemporaryDirectory(prefix="telar-ghost-", dir="/tmp") as directory:
        line = "echo telar-inline-suggestion-smoke"
        draft = "echo telar-inline-sugg"
        env = dict(os.environ, TELAR_DATA_DIR=directory, TELAR_TEST_HIDDEN="1",
                   TELAR_DUMP_AFTER="3500",
                   TELAR_DEBUG_OPS=f"key:escape,input:{line},type:{draft},key:right")
        env.pop("TELAR_AUTORUN", None)
        output = subprocess.run([str(ROOT / "target/debug/telar")], cwd=ROOT, env=env,
                                check=True, text=True, capture_output=True, timeout=20).stdout
        assert f'composer text="{line}" menu_open=false' in output, output
        with sqlite3.connect(Path(directory) / "telar.db") as conn:
            saved = conn.execute("SELECT command FROM command_history").fetchall()
        assert saved == [(line,)], saved  # The arrow fills the draft; it never executes a second command.
    print("PASS: Right Arrow accepts a live history suggestion in the composer without executing it")


def check_appearance():
    with tempfile.TemporaryDirectory(prefix="telar-theme-", dir="/tmp") as directory:
        env = dict(os.environ, TELAR_DATA_DIR=directory, TELAR_TEST_HIDDEN="1",
                   TELAR_DUMP_AFTER="6800", TELAR_DEBUG_OPS=(
                       "split,input:sleep 2; echo appearance-pty-alive,"
                       "settings,theme:classic:rose-pine-dawn,theme:classic:tokyo-night,key:escape,"
                       "type:appearance-draft,settings,theme:classic:rose-pine-dawn,key:escape"
                   ))
        env.pop("TELAR_AUTORUN", None)

        def dump():
            return subprocess.run([str(ROOT / "target/debug/telar")], cwd=ROOT, env=env,
                                  check=True, text=True, capture_output=True, timeout=25).stdout

        first = dump()
        assert first.count("settings_open=true") == 3, first
        assert "appearance id=classic:rose-pine-dawn bg=#faf4ed settings_open=false" in first, first
        assert "| appearance-pty-alive" in first, first
        assert 'composer text="appearance-draft"' in first, first
        before = terminal_records(Path(directory) / "telar.db")
        assert len(before) == 2, before
        env.pop("TELAR_DEBUG_OPS")
        env["TELAR_DUMP_AFTER"] = "2000"
        assert "appearance id=classic:rose-pine-dawn bg=#faf4ed settings_open=false" in dump()
        assert terminal_records(Path(directory) / "telar.db") == before
    print("PASS: Settings shortcut and Escape, live dark/light palette swaps, PTY and draft preservation, theme persistence")


def check_settings_keyboard():
    with tempfile.TemporaryDirectory(prefix="telar-keys-", dir="/tmp") as directory:
        ops = ["settings", "key:shift-tab", "key:enter", "key:tab"]
        ops += ["key:down"] * 4 + ["key:enter"]  # Rosé Pine Dawn
        ops += ["key:shift-tab"] * 8 + ["key:enter"]  # Agents (past the notification and quiet mode toggles)
        ops += ["key:tab", "key:enter"]  # Edit the first agent
        ops += ["key:tab", "key:tab", "key:enter", "key:escape"]  # Apply Indigo and close
        env = dict(os.environ, TELAR_DATA_DIR=directory, TELAR_TEST_HIDDEN="1",
                   TELAR_DUMP_AFTER="12500", TELAR_DEBUG_OPS=",".join(ops))
        env.pop("TELAR_AUTORUN", None)
        output = subprocess.run([str(ROOT / "target/debug/telar")], cwd=ROOT, env=env,
                                check=True, text=True, capture_output=True, timeout=25).stdout
        assert "appearance id=classic:rose-pine-dawn bg=#faf4ed settings_open=false" in output, output
        assert "window_blur=Off opacity=1.00" in output, output
        with sqlite3.connect(Path(directory) / "telar.db") as conn:
            value, = conn.execute("SELECT value FROM kv WHERE key='appearance.v1'").fetchone()
        prefs = json.loads(value)
        assert prefs["agents"] == {"claude": 0x6D72F0}, prefs
        assert prefs["blur"] == "off", prefs
        assert prefs["notifications"] == {"done": True, "waiting": True, "error": True, "quiet": False}, prefs
    print("PASS: keyboard navigation through theme results, global blur and agent color controls")


def check_custom_blur():
    with tempfile.TemporaryDirectory(prefix="telar-blur-", dir="/tmp") as directory:
        ops = ["settings", "key:shift-tab", "key:shift-tab", "key:enter"]  # Custom
        ops += ["key:tab", "key:tab", "key:end", "key:left"]  # Window Opacity: 100% -> 99%
        ops += ["key:tab", "key:end"]  # Window Blur Radius: 64
        ops += ["key:tab"] + ["key:down"] * 4 + ["key:enter", "key:escape"]  # Switch to Dawn
        env = dict(os.environ, TELAR_DATA_DIR=directory, TELAR_TEST_HIDDEN="1",
                   TELAR_DUMP_AFTER="10000", TELAR_DEBUG_OPS=",".join(ops))
        env.pop("TELAR_AUTORUN", None)

        def dump():
            return subprocess.run([str(ROOT / "target/debug/telar")], cwd=ROOT, env=env,
                                  check=True, text=True, capture_output=True, timeout=25).stdout

        def check(output):
            assert "appearance id=classic:rose-pine-dawn bg=#faf4ed settings_open=false" in output, output
            assert "window_blur=On opacity=0.99 radius=Some(64)" in output, output

        check(dump())
        with sqlite3.connect(Path(directory) / "telar.db") as conn:
            value, = conn.execute("SELECT value FROM kv WHERE key='appearance.v1'").fetchone()
        prefs = json.loads(value)
        assert prefs["blur_radius"] == 64 and prefs["window_opacity"] == 99, value
        env.pop("TELAR_DEBUG_OPS")
        env["TELAR_DUMP_AFTER"] = "2000"
        check(dump())
    print("PASS: independent native blur radius and opacity, preserved across theme switch and restart")


def check_command_blocks():
    """Each composer command becomes a block with its result, in every shell."""
    for shell in ("/bin/zsh", "/bin/bash", "/opt/homebrew/bin/fish"):
        if not Path(shell).exists():
            continue
        with tempfile.TemporaryDirectory(prefix="telar-blocks-", dir="/tmp") as directory:
            env = dict(os.environ, SHELL=shell, TELAR_DATA_DIR=directory, TELAR_TEST_HIDDEN="1",
                       TELAR_NO_UPDATE_CHECK="1", TELAR_DUMP_AFTER="7000",
                       TELAR_DEBUG_OPS="input:echo block-one,input:false")
            env.pop("TELAR_AUTORUN", None)
            output = subprocess.run([str(ROOT / "target/debug/telar")], cwd=ROOT, env=env,
                                    check=True, text=True, capture_output=True, timeout=30).stdout
            blocks = [line for line in output.splitlines() if line.startswith("block[")]
            assert len(blocks) == 2, (shell, output)
            assert 'command="echo block-one"' in blocks[0] and "Some((Some(0)," in blocks[0], blocks
            assert 'command="false"' in blocks[1] and "Some((Some(1)," in blocks[1], blocks
    print("PASS: composer commands become blocks with exit status in zsh, bash and fish")


def check_cmd_close():
    """A plain click on × asks first; ⌘-click closes and stops the job."""

    def sleeping(marker):
        out = subprocess.run(["ps", "-axo", "command="], text=True, capture_output=True).stdout
        return any(line.split() == ["sleep", marker] for line in out.splitlines())

    def launch(ops):
        # A per-run duration marks this run's job, so stray `sleep`s never match.
        marker = str(100000 + secrets.randbelow(900000))
        with tempfile.TemporaryDirectory(prefix="telar-close-", dir="/tmp") as directory, \
                tempfile.TemporaryFile("w+") as stderr:
            env = dict(os.environ, TELAR_DATA_DIR=directory, TELAR_TEST_HIDDEN="1",
                       TELAR_NO_UPDATE_CHECK="1", TELAR_DUMP_AFTER="6000",
                       TELAR_DEBUG_OPS=",".join(["split", f"input:sleep {marker}", *ops]))
            env.pop("TELAR_AUTORUN", None)
            # stderr goes to a file so a chatty app can never fill a pipe and stall.
            process = subprocess.Popen([str(ROOT / "target/debug/telar")], cwd=ROOT, env=env,
                                       text=True, stdout=subprocess.PIPE, stderr=stderr)
            lines = queue.Queue()
            threading.Thread(target=lambda: [lines.put(l) for l in process.stdout] + [lines.put(None)],
                             daemon=True).start()
            output, alive_after_close = [], None
            deadline = time.monotonic() + 30
            try:
                while True:
                    remaining = deadline - time.monotonic()
                    assert remaining > 0, "App did not exit: " + "".join(output)
                    try:
                        line = lines.get(timeout=remaining)
                    except queue.Empty:
                        continue
                    if line is None:
                        break
                    output.append(line)
                    if line.startswith("close_term") and alive_after_close is None and ops[-1].endswith(":cmd"):
                        time.sleep(1)  # Let SIGTERM land while the app keeps running.
                        alive_after_close = sleeping(marker)
                process.wait(timeout=max(deadline - time.monotonic(), 1))
            finally:
                if process.poll() is None:
                    process.kill()
                    process.wait(timeout=5)
            stderr.seek(0)
            assert process.returncode == 0, stderr.read()
            assert not sleeping(marker), "The job outlived the app"
            return "".join(output), alive_after_close

    asked, _ = launch(["close_term"])
    assert "close_term modal=true" in asked, asked
    assert "terms=[1, 2]" in asked, asked
    forced, alive = launch(["close_term", "close_term:cmd"])
    assert forced.count("close_term modal=") == 2, forced
    assert "close_term modal=false" in forced.split("close_term modal=true", 1)[1], forced
    assert "terms=[1] " in forced, forced
    assert alive is False, "⌘-close left the foreground job running"
    print("PASS: × asks before terminating; ⌘-click dismisses the dialog, closes the terminal and stops its job")


def main():
    # Keep Unix socket paths short even on macOS with a long default TMPDIR.
    with tempfile.TemporaryDirectory(prefix="telar-smoke-", dir="/tmp") as directory:
        env = dict(os.environ)
        env.pop("TELAR_AUTORUN", None)
        env.pop("TELAR_PRINT_CONFIG", None)
        env.update(
            TELAR_DATA_DIR=directory,
            TELAR_TEST_HIDDEN="1",
            TELAR_DEBUG_OPS="split,input:yes smoke | head -n 20000; echo review-smoke-ok,new_ws:Review,close,reopen:Review",
            TELAR_DUMP_AFTER="6500",
        )
        # A refused stale socket must be recoverable without manual deletion.
        stale_path = Path(directory) / "telar.sock"
        stale = socket.socket(socket.AF_UNIX)
        stale.bind(str(stale_path))
        stale.close()
        first = run(env, check_singleton=True)
        assert "| review-smoke-ok" in first, "Composer command did not execute in PTY"
        db = Path(directory) / "telar.db"
        check_history_and_integration(db, Path(directory))
        before = terminal_records(db)
        assert len(before) == 3, "Expected split terminals and reopened workspace terminal"
        env.pop("TELAR_DEBUG_OPS")
        env["TELAR_DUMP_AFTER"] = "2500"
        run(env)
        assert terminal_records(db) == before, "Terminal records changed after restart"
        env["TELAR_AUTORUN"] = "sleep 3"
        env["TELAR_DUMP_AFTER"] = "2450"
        running = run(env)
        assert any(line.startswith("running_command[") and line.endswith('=Some("sleep")')
                   for line in running.splitlines()), "Foreground process not labeled"
        env["TELAR_DUMP_AFTER"] = "5500"
        finished = run(env)
        assert all(line.endswith("=None") for line in finished.splitlines()
                   if line.startswith("running_command[")), "Foreground process label did not clear"
    print("PASS: PTY flood/composer, history + shell integration, live command labels, split, close/reopen, restart, exclusive startup, stale recovery, socket cleanup and SQLite integrity")


if __name__ == "__main__":
    main()
    check_composer_autosuggestion()
    check_appearance()
    check_settings_keyboard()
    check_custom_blur()
    check_cmd_close()
    check_command_blocks()
