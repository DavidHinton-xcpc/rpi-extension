#!/usr/bin/env python3
"""Exercise the terminal frontend against native RPC sessions."""

import argparse
import base64
import errno
import fcntl
import json
import os
import pty
from pathlib import Path
import re
import random
import select
import shlex
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import termios
import threading
import time
import zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


ALT_ENTER = b"\x1b[?1049h"
ALT_EXIT = b"\x1b[?1049l"
PASTE_ON = b"\x1b[?2004h"
PASTE_OFF = b"\x1b[?2004l"
PROMPT = "parity 输入"
TAIL = "with the fixture end marker"
REPLY = f"Parity answer {TAIL}"
QUESTION = "Choose the parity option"
CONTROL = re.compile(rb"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b\[[0-?]*[ -/]*[@-~]")


class Model(BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        messages = request["messages"]
        user = next(message for message in reversed(messages) if message["role"] == "user")
        content = user["content"]
        if isinstance(content, list):
            content = "".join(part.get("text", "") for part in content)
        self.server.prompts.append(content)

        if any(message["role"] == "system" and "context summarization assistant" in str(message["content"])
               for message in messages):
            self.server.compaction_requests.append(messages)
            deltas = [{"content": "## Goal\nSummarize the native fixture conversation."}]
            reason = "stop"
        elif (getattr(self.server, "resume_interrupted", None) is not None
              and self.server.resume_interrupted.is_set()
              and any("queue fixture resume source" in str(message["content"]) for message in messages)):
            # Recovery may append a continuation directive as the latest user
            # message. The original request must remain in the model context.
            self.server.resume_context = messages
            deltas = [{"content": "Native answer for queue fixture resume source"}]
            reason = "stop"
        elif (content.startswith("/greet-fixture")
              or any(marker in content for marker in ("Private skill marker", "Fixture rendered"))):
            self.server.resource_prompts.append(content)
            if not self.server.prompt_reply_release.wait(35):
                return
            deltas = [{"content": "Native model received the resource fixture."}]
            reason = "stop"
        elif content.startswith("/skill:parity-missing"):
            deltas = [{"content": "Model received the unknown skill."}]
            reason = "stop"
        elif getattr(self.server, "echo_input", False):
            self.server.tree_requests.append(messages)
            # Cross the streaming renderer's incomplete-line buffer before
            # the fixture holds the response open to exercise a follow-up.
            deltas = [{"content": f"Received input [{content}] " + "x" * 76}]
            reason = "stop"
        elif content == "/unregistered fixture":
            deltas = [{"content": "Unregistered slash line reached the model."}]
            reason = "stop"
        elif content == "draft-must-survive":
            deltas = [{"content": "Native model received the preserved draft."}]
            reason = "stop"
        elif content.startswith("queue fixture "):
            self.server.queue_prompts.append(content)
            if content.startswith("queue fixture recovered "):
                blocks = user["content"] if isinstance(user["content"], list) else []
                images = [part["image_url"]["url"] for part in blocks if part["type"] == "image_url"]
                self.server.recovered_images[content] = images
                if not self.server.prompt_reply_release.wait(35):
                    return
            if content in ("queue fixture initial", "queue fixture abort source"):
                self.server.queue_started.set()
                if not self.server.queue_release.wait(40) or content == "queue fixture abort source":
                    return
            if content == "queue fixture resume source" and not self.server.resume_interrupted.is_set():
                self.server.queue_started.set()
                self.server.queue_release.wait(40)
                return
            deltas = [{"content": f"Native answer for {content}"}]
            reason = "stop"
        elif "tree fixture independent side turn" in content:
            deltas = [{"content": "Independent side reply from loopback model"}]
            reason = "stop"
        elif content == "tidy spacing fixture":
            count = sum(m["role"] == "tool" for m in messages)
            if count and not self.server.tidy_continue[count - 1].wait(20):
                return
            if count < 2:
                deltas = [{"tool_calls": [{"index": 0, "id": f"spacing-{count}", "type": "function",
                          "function": {"name": "bash", "arguments": json.dumps({"command": "printf quick"})}}]}]
                reason = "tool_calls"
            else:
                deltas = [{"content": "Spacing fixture finished."}]
                reason = "stop"
        elif content.startswith("tree fixture "):
            if content.startswith("tree fixture scoped workspace"):
                self.server.private_key_seen = self.headers.get("Authorization") == "Bearer loopback-credential-fixture"
            self.server.tree_requests.append(messages)
            if content == "tree fixture tools changed":
                self.server.selected_controls = (request["model"], [tool["function"]["name"] for tool in request.get("tools", [])])
            if not self.server.prompt_reply_release.wait(35):
                return
            deltas = [{"content": f"Native branch response {content}"}]
            reason = "stop"
        elif messages[-1]["role"] == "tool":
            self.server.answers.append(messages[-1]["content"])
            # Exceed the native provider's 64-byte batch before gating the tail.
            prefix = "The terminal fixture streams this paragraph before settling.\n\nParity answer "
            deltas = [{"content": prefix}, {"content": TAIL}]
            reason = "stop"
        else:
            self.server.prompt_started.set()
            if not self.server.ask_now.wait(20):
                return
            arguments = {"question": QUESTION, "options": ["First fixture", "Second fixture"]}
            if content == "batch dialog fixture":
                arguments = {"questions": [
                    {"id": "choices", "question": "Select fixture items", "allowMultiple": True,
                     "options": ["First item", "Second item", "Third item"]},
                    {"id": "text", "question": "Type a fixture response", "suggest": "Suggested value"},
                ]}
            if content == "confirm dialog fixture":
                arguments = {"type": "confirm", "summary": "Confirm fixture action"}
            deltas = [{"tool_calls": [{"index": 0, "id": "parity-tool", "type": "function",
                        "function": {"name": "ask_user", "arguments": json.dumps(arguments)}}]}]
            reason = "tool_calls"

        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for index, delta in enumerate(deltas):
            self.send_frame({"choices": [{"index": 0, "delta": delta, "finish_reason": None}]})
            if reason == "stop" and index == 0 and not self.server.finish_response.wait(20):
                return
        usage = {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}
        if content.startswith("tree fixture cache "):
            usage = {"prompt_tokens": 4096, "completion_tokens": 5, "total_tokens": 4101,
                     "prompt_tokens_details": {"cached_tokens": 4096 if content.endswith("warm") else 0}}
        self.send_frame({"choices": [{"index": 0, "delta": {}, "finish_reason": reason}],
                         "usage": usage})
        self.wfile.write(b"data: [DONE]\n\n")

    def send_frame(self, frame):
        self.wfile.write(f"data: {json.dumps(frame)}\n\n".encode())
        self.wfile.flush()


class Terminal:
    def __init__(self, argv, cwd, env):
        self.master, self.slave = pty.openpty()
        self.output = bytearray()
        self.original = termios.tcgetattr(self.slave)
        try:
            self.resize(38, 116)
            self.process = subprocess.Popen(argv, cwd=cwd, env=env, stdin=self.slave,
                                            stdout=self.slave, stderr=self.slave,
                                            start_new_session=True)
        except BaseException:
            os.close(self.master)
            os.close(self.slave)
            raise

    def __enter__(self):
        return self

    def __exit__(self, *_exc):
        try:
            if self.process.poll() is None:
                self.process.terminate()
                try:
                    self.process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    self.process.kill()
                    self.process.wait(timeout=5)
        finally:
            if self.master is not None:
                os.close(self.master)
            os.close(self.slave)

    def resize(self, rows, columns):
        self.size = (rows, columns)
        fcntl.ioctl(self.slave, termios.TIOCSWINSZ, struct.pack("HHHH", rows, columns, 0, 0))
        if hasattr(self, "process"):
            self.process.send_signal(signal.SIGWINCH)

    def send(self, data):
        assert os.write(self.master, data) == len(data)

    def receive(self, timeout):
        if select.select([self.master], [], [], timeout)[0]:
            try:
                self.output.extend(os.read(self.master, 65536))
            except OSError as error:
                if error.errno != errno.EIO:
                    raise

    def wait_for(self, marker, *, offset=0, visible=True, timeout=20):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            output = self.output[offset:]
            if marker in (CONTROL.sub(b"", output) if visible else output):
                return
            if self.process.poll() is not None:
                break
            self.receive(0.1)
        output = CONTROL.sub(b"", self.output).decode(errors="replace")
        raise AssertionError(f"missing {marker!r} (exit {self.process.poll()}): {output[-1800:]!r}")

    def wait_screen(self, text, *, timeout=30, after=None):
        # A diff can reuse almost all of the previous row. Check the actual
        # cells, not a substring of a concatenation of unrelated frames.
        from tui_screen import screen
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            lines, _ = screen(self.output, *self.size)
            start = 0
            if after:
                # Retain only rows below the last matching notice. A previous
                # request can have the same completion text still on screen.
                start = next((i + 1 for i in reversed(range(len(lines))) if after in lines[i]), len(lines))
            if any(text in line for line in lines[start:]):
                return
            self.receive(0.1)
        raise AssertionError(f"missing {text!r} on screen: {lines!r}")

    def wait_settled(self, *, offset, timeout=30, state=b"done"):
        # The terminal can emit the status before drawing the final text frame.
        working = self.output.rfind(b"\x1b]7501;state=working", 0, offset)
        self.wait_for(b"\x1b]7501;state=" + state + b":app=rpi-tui", visible=False,
                      offset=working if working >= 0 else offset, timeout=timeout)

    def verify_current_model(self, model, *, shortcut=False):
        # A model switch may repaint only a few cells in the footer. Reopen
        # the model picker and assert its authoritative current selection.
        self.send(b"\x0c" if shortcut else b"/model\r")
        self.wait_screen(f"fixture/{model} (current)")
        self.send(b"\x03")

    def quit(self):
        self.send(b"/quit\r")
        self.finish(0)
        assert PASTE_OFF in self.output, "bracketed paste was not restored"
        self.assert_restored()

    def assert_restored(self):
        restored = termios.tcgetattr(self.slave)
        original = self.original[:]
        if sys.platform == "darwin":
            # Darwin marks pending input for reprocessing when ICANON is restored.
            # PENDIN is kernel state and is cleared by the next terminal read.
            original[3] &= ~termios.PENDIN
            restored[3] &= ~termios.PENDIN
        assert restored == original, ("terminal mode was not restored", original, restored)

    def finish(self, expected):
        deadline = time.monotonic() + 40
        while self.process.poll() is None and time.monotonic() < deadline:
            self.receive(0.1)
        self.receive(0.1)
        assert self.process.poll() == expected, (self.process.poll(), self.output[-5000:])


def configure(root, port, version):
    for directory in ("agent", "home", "project", "sessions"):
        (root / directory).mkdir(parents=True)
    (root / "agent/models.json").write_text(json.dumps({"providers": {"fixture": {
        "api": "openai-completions", "baseUrl": f"http://127.0.0.1:{port}/v1",
        "apiKey": "local-fixture", "models": [{"id": "parity-model", "contextWindow": 32768,
                                               "maxTokens": 256}, {"id": "alternate-model", "contextWindow": 32768,
                                                                   "maxTokens": 256}],
    }}}))
    (root / "agent/settings.json").write_text(json.dumps({"lastRpiChangelogVersion": version,
                                                        "retry": {"enabled": False},
                                                        "defaultProvider": "fixture",
                                                        "defaultModel": "parity-model"}))
    # The fixture uses only its isolated agent resources. Decline workspace
    # resources so native startup does not scan the machine's ancestor folders.
    project = str((root / "project").resolve())
    (root / "agent/trust.json").write_text(json.dumps({project: False}))
    return {
        "HOME": str(root / "home"), "PATH": os.environ.get("PATH", os.defpath),
        "RPI_CODING_AGENT_DIR": str(root / "agent"), "TERM": "xterm-256color",
        "LANG": "en_US.UTF-8", "RPI_KITTY_KEYBOARD": "0", "RPI_PROGRAM_STATUS": "1",
        # Live release notices would change the older host's welcome screen.
        "RPI_DISABLE_UPDATE_CHECK": "1",
        "NO_PROXY": "127.0.0.1", "NO_COLOR": "1",
    }


def verify_startup_updates(host, tui, extension, root, server, version):
    """Query the real host with a fresh cache and an unreachable loopback proxy."""
    from tui_screen import screen
    env = configure(root, server.server_port, version)
    env.pop("RPI_DISABLE_UPDATE_CHECK")
    env.update(dict.fromkeys(("HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"), "http://127.0.0.1:1"))
    agent = root / "agent"
    (agent / ".setup_done").touch()
    (agent / "native-packages.json").write_text(json.dumps([
        {"name": "fixture-addon", "version": "1.0.0", "artifacts": ["fixture-addon.so"]}]))
    (agent / "update-check.json").write_text(json.dumps({
        "checkedAt": int(time.time() * 1000), "rpiLatest": "99.0.1",
        "nativePackages": {"fixture-addon": "2.0.0"}}))
    for regular, command in [
            (False, [tui, "--rpi", host, "--tui-mode", "fullscreen"]),
            (True, [host, "--extension", extension, "--tui", "--tui-screen=regular"])]:
        with Terminal([*command, "--no-session"], root / "project", env) as terminal:
            terminal.resize(52, 116)
            terminal.wait_for(b":app=rpi-tui", visible=False)
            terminal.wait_screen("New version 99.0.1 is available. Run rpi update.")
            terminal.wait_screen("Run rpi extension update fixture-addon")
            if regular:
                terminal.wait_screen("Update: rpi 99.0.1 available | rpi update")
            terminal.send(b"tree fixture updates\r")
            terminal.wait_screen("Native branch response tree fixture updates")
            terminal.wait_screen("↑10 ↓5")
            rows, _ = screen(terminal.output, *terminal.size)
            assert rows.count(" Update Available") == rows.count(" Package Update Available") == 1, rows
            assert rows.index(" fixture-addon 1.0.0 -> 2.0.0") < rows.index(" tree fixture updates"), rows
            assert any(row.startswith("Update: ") for row in rows) == regular, rows
            if regular:
                # Compare actual cells between provider requests, including
                # a /tidy notice arriving in the middle of consecutive calls.
                hint = "Update: rpi 99.0.1 available | rpi update"
                terminal.send(b"/tidy on\r")
                terminal.wait_screen("Tidy mode is on.")
                server.tidy_continue = [threading.Event(), threading.Event()]
                try:
                    terminal.send(b"tidy spacing fixture\r")
                    terminal.wait_screen("▸ 1 call · bash ×1")
                    rows, _ = screen(terminal.output, *terminal.size)
                    group = rows.index("  ▸ 1 call · bash ×1")
                    terminal.wait_screen(hint, after="▸ 1 call")
                    rows, _ = screen(terminal.output, *terminal.size)
                    assert rows[group+1:group+3] == ["", hint], rows
                    terminal.send(b"/tidy\r")
                    terminal.wait_screen(hint, after="Tidy mode is on.")
                    server.tidy_continue[0].set()
                    terminal.wait_screen("▸ 2 calls · bash ×2")
                    rows, _ = screen(terminal.output, *terminal.size)
                    assert rows[group:group+5] == ["  ▸ 2 calls · bash ×2", "",
                                                   "   ℹ Tidy mode is on.", "", hint], rows
                    server.tidy_continue[1].set()
                    terminal.wait_screen("2 tool calls · bash ×2")
                    rows, _ = screen(terminal.output, *terminal.size)
                    assert rows[group] == "  ▸ 2 calls · bash ×2", rows
                    assert rows.count("   ℹ Tidy mode is on.") == 1, rows
                finally:
                    for gate in server.tidy_continue:
                        gate.set()
            terminal.send(b"/new\r")
            terminal.wait_screen("Started a new ephemeral session")
            rows, _ = screen(terminal.output, *terminal.size)
            assert not any("Update Available" in row or row.startswith("Update: ") for row in rows), rows
            terminal.quit()


def verify_regular_exit(host, tui, extension, root, port, version):
    """Replay real terminal cells, including the output after raw mode ends."""
    from tui_screen import screen
    env = configure(root, port, version)
    (root / "agent/.setup_done").touch()
    commands = ([tui, "--rpi", host, "--tui-mode", "regular"],
                [host, "--extension", extension, "--tui", "--tui-screen=regular"])
    for command in commands:
        for footer, rows in (("full", 2), ("context", 1), ("hidden", 0)):
            with Terminal([*command, "--tui-footer", footer], root / "project", env) as terminal:
                terminal.resize(60, 140)
                terminal.wait_for(b"\x1b]7501;state=idle:app=rpi-tui", visible=False)
                terminal.send(b"exit draft")
                terminal.wait_screen("exit draft")
                # A PTY read can stop in the middle of the bottom border.
                deadline = time.monotonic() + 5
                while True:
                    before, _ = screen(terminal.output, *terminal.size)
                    border = before.index(" exit draft") + 1
                    if (before[border] == "─" * terminal.size[1]
                            and (not rows or before[border + 1].endswith("/project"))
                            and (rows != 2 or "parity-model" in before[border + 2])
                            and terminal.output.rfind(b"\x1b[?2026l") > terminal.output.rfind(b"\x1b[?2026h")):
                        break
                    assert time.monotonic() < deadline, (footer, before)
                    terminal.receive(.05)
                terminal.send(b"\x03\x03\x03\x03")
                terminal.finish(0)
                terminal.assert_restored()
                assert ALT_ENTER not in terminal.output and ALT_EXIT not in terminal.output
                assert b"^C" not in terminal.output
                after, cursor = screen(terminal.output, *terminal.size)
                hint = border + rows + 1
                assert after[border:hint] == before[border:hint], (footer, before, after)
                assert re.fullmatch(r"To resume this session: rpi --session [0-9a-f-]{36}", after[hint]), after
                assert after[hint + 1:hint + 3] == ["", "Goodbye!"], after
                assert cursor == (hint + 3, 0), (footer, cursor, after)


def verify_transcript(terminal, server):
    terminal.wait_for(b"(fixture) parity-model", timeout=90)
    terminal.resize(33, 100)
    terminal.send(b"\x1b[200~" + PROMPT.encode() + b"\x1b[201~\r")
    deadline = time.monotonic() + 30
    while not server.prompt_started.is_set() and time.monotonic() < deadline:
        terminal.receive(.1)
    assert server.prompt_started.is_set(), "fixture did not receive the prompt"
    terminal.send(b"\x1b[200~draft-must-survive\x1b[201~")
    terminal.wait_for(b"draft-must-survive", timeout=15)
    server.ask_now.set()
    terminal.wait_for(b"Enter select", timeout=60)
    terminal.send(b"\r")
    terminal.wait_for(b"fixture streams this paragraph", timeout=60)
    assert TAIL.encode() not in terminal.output, "fixture tail displayed before release"
    server.finish_response.set()
    terminal.wait_for(TAIL.encode(), timeout=30)
    terminal.wait_settled(offset=terminal.output.find(TAIL.encode()), timeout=30)
    assert server.prompts == [PROMPT, PROMPT], server.prompts
    assert any("First fixture" in answer for answer in server.answers), server.answers
    # Submit the restored editor, since a diff renderer may keep existing
    # characters on screen without printing the whole draft a second time.
    terminal.send(b"\r")
    terminal.wait_for(b"Native model received the preserved draft.", timeout=30)
    terminal.wait_settled(offset=terminal.output.find(b"Native model received the preserved draft."))
    assert server.prompts[-1] == "draft-must-survive", server.prompts


def submit_running_prompt(terminal, server, data):
    # Keep the provider response gated until the running status has been
    # rendered. A fast response may otherwise settle between redraws.
    offset = len(terminal.output)
    server.prompt_reply_release.clear()
    try:
        terminal.send(data)
        terminal.wait_for(b"Working", offset=offset, timeout=25)
    finally:
        server.prompt_reply_release.set()
    return offset


def verify_queue(host, tui, root, env, server):
    server.finish_response.set()
    server.queue_started.clear()
    server.queue_release.clear()
    server.queue_prompts.clear()
    with Terminal([tui, "--rpi", host, "--registry", root / "queue-index.json"],
                  root / "project", env) as terminal:
        terminal.wait_for(b"(fixture) parity-model", timeout=60)
        terminal.send(b"\x1b[200~queue fixture initial\x1b[201~\r")
        deadline = time.monotonic() + 20
        while not server.queue_started.is_set() and time.monotonic() < deadline:
            terminal.receive(.1)
        assert server.queue_started.is_set(), "native model never received the first prompt"
        terminal.send(b"\x1b[200~queue fixture steering\x1b[201~\r")
        terminal.wait_screen("Steering: queue fixture steering")
        terminal.send(b"\x1b[200~queue fixture follow-up\x1b[201~\x1b\r")
        terminal.wait_screen("Follow-up: queue fixture follow-up")
        terminal.wait_screen("to edit all queued messages")
        server.queue_release.set()
        final = b"Native answer for queue fixture follow-up"
        terminal.wait_for(final, timeout=45)
        assert server.queue_prompts == ["queue fixture initial", "queue fixture steering", "queue fixture follow-up"], server.queue_prompts
        terminal.quit()


def fixture_png(seed, side=416):
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))
    rng = random.Random(seed)
    rows = b"".join(b"\0" + rng.randbytes(side * 3) for _ in range(side))
    header = struct.pack(">IIBBBBB", side, side, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")


def verify_abort_reclaims_images(host, tui, root, env, server, *, remote=None, dequeue=False,
                                 pending_switch=None):
    models_path = root / "agent/models.json"
    original = models_path.read_bytes()
    models = json.loads(original)
    models["providers"]["fixture"]["models"][0]["input"] = ["text", "image"]
    models_path.write_text(json.dumps(models))
    server.queue_started.clear()
    server.queue_release.clear()
    server.recovered_images = {}
    colors = {"red": 1, "blue": 2}
    expected = {}
    case = pending_switch or ("dequeue" if dequeue else "abort")
    registry = root / f"abort-queue-{case}-index.json"
    command = [tui, "--connect", remote] if remote else [tui, "--rpi", host, "--registry", registry]
    try:
        if dequeue:
            env = dict(env, TERM="xterm-kitty", KITTY_WINDOW_ID="1")
            env.pop("TMUX", None)
        with Terminal(command, root / "project", env) as terminal:
            terminal.wait_for(b"(fixture) parity-model", timeout=60)
            if dequeue:
                terminal.send(b"/images\r")
                terminal.wait_for(b"Placeholder only")
                terminal.send(b"\x1b[B\r")
                terminal.wait_for(b"Inline images disabled.")
                preferences = root / "agent/settings.json"
                assert json.loads(preferences.read_text())["showImages"] is False
            terminal.send(b"/resume-pending\r")
            terminal.wait_for(b"No interrupted run to resume")
            terminal.send(b"\x1b[200~queue fixture abort source\x1b[201~\r")
            deadline = time.monotonic() + 20
            while not server.queue_started.is_set() and time.monotonic() < deadline:
                terminal.receive(.1)
            assert server.queue_started.is_set(), "native model never received the abort test prompt"
            for color, seed in colors.items():
                image = fixture_png(seed)
                path = root / f"{color}.png"
                path.write_bytes(image)
                text = f"queue fixture recovered {color}"
                expected[text] = ["data:image/png;base64," + base64.b64encode(image).decode()]
                terminal.send(b"\x1b[200~" + os.fsencode(path) + b"\x1b[201~")
                terminal.send(b"\x1b[200~" + text.encode() + b"\x1b[201~" + (b"\r" if color == "red" else b"\x1b\r"))
                terminal.wait_screen(("Steering: " if color == "red" else "Follow-up: ") + text)
            terminal.send(b"/queue\r")
            terminal.wait_for("Follow-up · queue fixture recovered blue".encode())
            abort_at = len(terminal.output)
            if pending_switch:
                terminal.send(f"/{pending_switch}\r".encode())
            if dequeue:
                terminal.send(b"/dequeue\r")
                terminal.wait_for(b"Recovered 2 queued draft(s)", timeout=35)
                terminal.send(b"\x1b")
            else:
                terminal.send(b"\x1b")
                if pending_switch in ("new", "clear"):
                    terminal.wait_screen("Started new session ", timeout=35)
                elif pending_switch == "clone":
                    terminal.wait_for(b"Session switch cancelled.", offset=abort_at, timeout=35)
                else:
                    # The final abort event can replace the recovery notice in
                    # the same repaint. Check the restored editor, then submit
                    # both drafts below and verify the provider's image pairs.
                    terminal.wait_screen("Images attached: 1", timeout=35)
                    terminal.wait_screen("queue fixture recovered red", after="Images attached: 1")
            terminal.wait_settled(offset=abort_at, state=b"idle", timeout=30)
            server.queue_release.set()
            terminal.wait_screen("Images attached: 1")
            if pending_switch:
                count = 2 if pending_switch in ("new", "clear") else 1
                assert len(json.loads(registry.read_text())["sessions"]) == count
            if dequeue and not remote:
                # A same-session resume is harmless. A different destination
                # must not consume the second draft already released by the host.
                current_id = json.loads(registry.read_text())["sessions"][0]["sessionId"]
                terminal.send(f"\x15/resume {current_id}\r/clone\r".encode())
                terminal.wait_screen("Review recovered drafts with /draft-next")
                assert len(json.loads(registry.read_text())["sessions"]) == 1
                terminal.send(next(iter(expected)).encode())
            for index, text in enumerate(expected):
                if index == 1 and dequeue and not remote:
                    # Once the last pair is in the editor a failed fork can run.
                    # The image must survive the refresh with its text restored.
                    missing = "12345678-0000-0000-0000-000000000000"
                    terminal.send(f"\x15/fork {missing}\r".encode())
                    terminal.wait_screen(f"entry {missing} not found")
                    terminal.send(text.encode())
                offset = submit_running_prompt(terminal, server, b"\r")
                reply = f"Native answer for {text}".encode()
                terminal.wait_screen(reply.decode(), timeout=40)
                terminal.wait_settled(offset=len(terminal.output))
            assert server.recovered_images == expected, "recovered prompts did not retain their original image pairings"
            if pending_switch == "new":
                # A fresh drop has a transcript notice. Once /new removes
                # that notice the surviving attachments need a visible count.
                from tui_screen import screen
                terminal.send(b"\x1b[200~" + os.fsencode(root / "red.png") + b"\x1b[201~")
                terminal.wait_screen("Dropped images attached to the next prompt.")
                assert not any("Images attached:" in row for row in screen(terminal.output, *terminal.size)[0])
                terminal.send(b"/new\r")
                terminal.wait_screen("Images attached: 1")
                terminal.send(b"\x1b[200~" + os.fsencode(root / "blue.png") + b"\x1b[201~")
                terminal.wait_screen("Images attached: 2")
                terminal.send(b"/detach-images\rempty-draft")
                terminal.wait_screen("empty-draft")
                assert not any("Images attached:" in row for row in screen(terminal.output, *terminal.size)[0])
                terminal.send(b"\x15")
            if dequeue:
                terminal.wait_for(b"[Image]")
                assert b"\x1b_Ga=T," not in terminal.output, "hidden images were uploaded"
                image_at = len(terminal.output)
                terminal.send(b"/images set on\r")
                terminal.wait_for(b"\x1b_Ga=T,", offset=image_at, visible=False, timeout=30)
            terminal.quit()
    finally:
        server.queue_release.set()
        models_path.write_bytes(original)


def verify_pending_resume(host, tui, root, env, server, *, installed=False):
    server.finish_response.set()
    server.queue_started.clear()
    server.queue_release.clear()
    server.resume_interrupted = threading.Event()
    server.resume_context = None
    registry = root / "resume-crash-index.json"
    pid_file = root / "resume-crash-child"
    wrapper = root / "resume-crash-native"
    wrapper.write_text('#!/bin/sh\nprintf "%s\\n" "$$" > "$TUI_RESUME_PID"\nexec "$TEST_RPI" "$@"\n')
    wrapper.chmod(0o700)
    try:
        command = [tui, "--rpi", wrapper, "--registry", registry]
        with Terminal(command, root / "project", dict(env, TUI_RESUME_PID=str(pid_file), TEST_RPI=str(host))) as terminal:
            terminal.wait_for(b"(fixture) parity-model", timeout=60)
            session = json.loads(registry.read_text())["sessions"][0]["sessionId"]
            terminal.send(b"\x1b[200~queue fixture resume source\x1b[201~\r")
            deadline = time.monotonic() + 20
            while not server.queue_started.is_set() and time.monotonic() < deadline:
                terminal.receive(.1)
            assert server.queue_started.is_set(), "model never received the interrupted request"
            os.kill(int(pid_file.read_text()), signal.SIGKILL)
            terminal.finish(1)
            terminal.assert_restored()
    finally:
        server.resume_interrupted.set()
        server.queue_release.set()
    command = ([host, "--continue"] if installed
               else [tui, "--rpi", host, "--registry", registry, "--session-id", session])
    with Terminal(command, root / "project", env) as terminal:
        answer = b"Native answer for queue fixture resume source"
        terminal.wait_for(answer, timeout=45)
        assert server.resume_context, "resumed model call did not retain the interrupted prompt"
        if installed:
            terminal.wait_settled(offset=terminal.output.find(answer))
        terminal.quit()


def verify_compaction(host, tui, root, env, server):
    path = root / "agent/settings.json"
    original = path.read_bytes()
    settings = json.loads(original)
    settings["compaction"] = {"keepRecentTokens": 0}
    path.write_text(json.dumps(settings))
    server.finish_response.set()
    try:
        command = [tui, "--rpi", host, "--registry", root / "compaction-index.json"]
        with Terminal(command, root / "project", env) as terminal:
            terminal.wait_for(b"(fixture) parity-model", timeout=60)
            for label in ("begin", "middle", "last"):
                text = f"tree fixture compaction {label}"
                offset = submit_running_prompt(terminal, server, b"\x1b[200~" + text.encode() + b"\x1b[201~\r")
                reply = f"Native branch response {text}".encode()
                terminal.wait_for(reply, offset=offset, timeout=40)
                terminal.wait_settled(offset=terminal.output.find(reply, offset), timeout=30)
            focus = "Retain native fixture progress"
            first_call = len(server.compaction_requests)
            terminal.send(f"/compact {focus}\r".encode())
            terminal.wait_screen("ℹ Compacted 15 tokens: ## Goal", timeout=45)
            terminal.wait_screen("     Summarize the native fixture conversation.")
            assert b"compactionSummary" not in terminal.output
            assert b"Conversation compacted" not in terminal.output
            # A split turn also triggers a distinct prefix summary without the
            # custom focus. Check the requests from this compaction operation.
            assert any(focus in str(message["content"])
                       for request in server.compaction_requests[first_call:] for message in request)
            terminal.quit()

        # Fill the latest 50-entry page plus three older turns. A manual
        # compaction should acknowledge success without replacing that page.
        with Terminal(command, root / "project", env) as terminal:
            terminal.wait_screen("(fixture) parity-model")
            for i in range(28):
                offset = len(terminal.output)
                terminal.send(f"tree fixture page {i:02d}\r".encode())
                terminal.wait_for(b"\x1b]7501;state=done:", offset=offset, visible=False)
            terminal.send(b"/history older\r")
            older = "Native branch response tree fixture page 02"
            terminal.wait_screen(older)
            terminal.send(b"/compact\r")
            terminal.wait_screen("Conversation compacted.", after=older)
            terminal.send(b"/history latest\r")
            terminal.wait_screen("tokens: ## Goal")
            terminal.quit()

        # Leave 14 tokens free so the first 15-token reply triggers automatic
        # compaction before the second reply. Pause the model after the cut.
        settings["compaction"]["reserveTokens"] = 32768 - 14
        path.write_text(json.dumps(settings))
        with Terminal(command, root / "project", env) as terminal:
            terminal.wait_screen("(fixture) parity-model")
            offset = submit_running_prompt(terminal, server, b"tree fixture compaction first\r")
            terminal.wait_settled(offset=offset)
            server.prompt_reply_release.clear()
            try:
                requests = len(server.tree_requests)
                terminal.send(b"tree fixture compaction second\r")
                deadline = time.monotonic() + 30
                while len(server.tree_requests) == requests and time.monotonic() < deadline:
                    terminal.receive(.1)
                assert len(server.tree_requests) > requests
                assert "## Goal" in str(server.tree_requests[-1])
                terminal.send(b"pending draft")
                terminal.wait_screen("pending draft")
                assert b"## Goal" not in terminal.output
            finally:
                server.prompt_reply_release.set()
            terminal.wait_screen("Native branch response tree fixture compaction second",
                                 after="tokens: ## Goal")
            terminal.send(b"\x15")
            terminal.quit()
    finally:
        path.write_bytes(original)


def verify_rejected_draft(tui, root, env):
    prompts = root / "rejected-draft-prompts"
    launcher = root / "rejected-draft-rpc"
    launcher.write_text(f"#!{sys.executable}\n" + """
import json
import os
import sys
print(json.dumps({"type":"ready", "protocol":"rpi",
                  "supportedCommands":["get_state","get_messages","prompt","stop"]}), flush=True)
count = 0
for line in sys.stdin:
    request = json.loads(line)
    kind = request["type"]
    reply = {"type":"response", "command":kind, "id":request["id"], "success":True}
    if kind == "get_state":
        reply["data"] = {"provider":"fixture","model":"draft-test"}
    elif kind == "get_messages":
        reply["data"] = {"messages":[],"hasMore":False,"total":0}
    elif kind == "prompt":
        count += 1
        with open(os.environ["TUI_DRAFT_PROMPTS"], "a") as log:
            log.write(request["message"] + "\\n")
        if count == 1:
            reply.update(success=False, error="fixture refused the prompt")
        else:
            reply["data"] = {"accepted":True}
    else:
        break
    print(json.dumps(reply), flush=True)
""")
    launcher.chmod(0o700)
    command = [tui, "--rpi", launcher, "--registry", root / "draft-index.json"]
    with Terminal(command, root / "project", dict(env, TUI_DRAFT_PROMPTS=str(prompts))) as terminal:
        terminal.wait_for(b"(fixture) draft-test", timeout=30)
        terminal.send(b"\x1b[200~  preserved prompt fixture  \x1b[201~\r")
        terminal.wait_for(b"fixture refused the prompt", timeout=30)
        # Make the restored whitespace internal so a second trim cannot
        # conceal the loss of the user's original draft.
        terminal.send(b"\x1b[H<\x1b[F>\r")
        expected = ["preserved prompt fixture", "<  preserved prompt fixture  >"]
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            terminal.receive(.1)
            if prompts.read_text().splitlines() == expected:
                break
        assert prompts.read_text().splitlines() == expected
        terminal.quit()


def verify_session_switch(host, tui, root, env, server):
    server.finish_response.set()
    registry = root / "switch-index.json"
    native_log = root / "switch-pids"
    wrapper = root / "switch-native"
    wrapper.write_text('#!/bin/sh\nprintf "%s\\n" "$$" >> "$TUI_SWITCH_PIDS"\nexec "$TEST_RPI" "$@"\n')
    wrapper.chmod(0o700)
    env = dict(env, TUI_SWITCH_PIDS=str(native_log), TEST_RPI=str(host))
    with Terminal([tui, "--rpi", wrapper, "--registry", registry], root / "project", env) as terminal:
        terminal.wait_for(b"(fixture) parity-model", timeout=60)
        original_pid = int(native_log.read_text().splitlines()[0])
        original = json.loads(registry.read_text())["sessions"][0]["sessionId"]
        terminal.send(b"/name Original fixture session\r")
        terminal.wait_for(b'Session renamed to "Original fixture session".', timeout=30)
        submit_running_prompt(terminal, server, b"\x1b[200~tree fixture switch origin\x1b[201~\r")
        original_reply = b"Native branch response tree fixture switch origin"
        terminal.wait_for(original_reply, timeout=45)
        terminal.wait_settled(offset=terminal.output.find(original_reply), timeout=30)

        def wait_sessions(count):
            deadline = time.monotonic() + 45
            while time.monotonic() < deadline:
                terminal.receive(.1)
                rows = json.loads(registry.read_text())["sessions"]
                if len(rows) == count:
                    return rows
            raise AssertionError(f"expected {count} saved sessions, got {rows!r}")

        terminal.send(b"/new\r")
        wait_sessions(2)
        deadline = time.monotonic() + 12
        while time.monotonic() < deadline:
            try:
                os.kill(original_pid, 0)
            except ProcessLookupError:
                break
            terminal.receive(.1)
        else:
            raise AssertionError("the previous native child survived an idle session switch")
        offset = len(terminal.output)
        terminal.send(f"/resume {original}\r".encode())
        terminal.wait_for(original_reply, offset=offset, timeout=45)
        terminal.send(b"/clone\r")
        rows = wait_sessions(3)
        assert any(row.get("parentSessionId") == original and row.get("relation") == "clone" for row in rows)
        assert any(row["sessionId"] == original and row["title"] == "Original fixture session" for row in rows)
        terminal.quit()
    fixture_bin = root / "fixture-bin"
    fixture_bin.mkdir()
    gh = fixture_bin / "gh"
    gh.write_text('#!/bin/sh\ncat > "$GIST_FIXTURE"\nprintf "https://gist.example.test/fixture\\n"\n')
    gh.chmod(0o700)
    gist = root / "gist.md"
    project = root / "project"
    export_env = dict(env, PATH=f"{fixture_bin}{os.pathsep}{env['PATH']}",
                      GIST_FIXTURE=str(gist), SSH_CONNECTION="terminal-clipboard-fixture")
    with Terminal([tui, "--rpi", wrapper, "--registry", root / "independent-name-index.json",
                   "--session-id", original], project, export_env) as terminal:
        # The footer places the working directory before the session title.
        # Give both fields room even under macOS runner temp directories.
        terminal.resize(38, max(116, len(str(project)) + 48))
        terminal.wait_for(b"Original fixture session", timeout=60)
        terminal.wait_for(original_reply, timeout=30)
        for format in ("md", "html", "jsonl", "md"):
            offset = len(terminal.output)
            terminal.send(f"/export {format}\r".encode())
            terminal.wait_for(b"Exported session to", offset=offset, timeout=30)
        for extension in ("md", "html", "jsonl"):
            artifact = project / f"Original fixture session.{extension}"
            assert original_reply in artifact.read_bytes(), artifact
        markdown = (project / "Original fixture session.md").read_bytes()
        assert (project / "Original fixture session-2.md").read_bytes() == markdown
        offset = len(terminal.output)
        terminal.send(b"/share clipboard\r")
        terminal.wait_for(b"Session transcript copied to the clipboard", offset=offset, timeout=30)
        assert b"\x1b]52;c;" + base64.b64encode(markdown) + b"\x07" in terminal.output[offset:]
        assert not gist.exists()
        terminal.send(b"/share\r")
        terminal.wait_for(b"https://gist.example.test/fixture", timeout=30)
        assert gist.read_bytes() == markdown
        terminal.quit()

    source = next((project / ".rpi/sessions").rglob(f"*_{original}.jsonl"))
    original_bytes = source.read_bytes()
    target = root / "other import workspace"
    target.mkdir()
    destination = root / "imported-sessions"
    with Terminal([tui, "--rpi", host, "--registry", root / "import-index.json",
                   "--session-dir", destination], target, env) as terminal:
        terminal.resize(38, max(116, len(str(target)) + 48))
        terminal.wait_for(b"(fixture) parity-model", timeout=60)
        command = f"/import {source}\r".encode()
        terminal.send(command)
        terminal.wait_for(original_reply, timeout=50)
        terminal.wait_for(b"Original fixture session", timeout=30)
        imported = next(destination.rglob(f"*_{original}.jsonl"))
        assert Path(json.loads(imported.read_bytes().splitlines()[0])["cwd"]).resolve() == target.resolve()
        assert source.read_bytes() == original_bytes
        terminal.send(command)
        terminal.wait_for(b"already exists", timeout=30)
        terminal.send(b"/trust no\r")
        terminal.wait_for(b"Current project marked untrusted", timeout=30)
        trust = root / "agent/trust.json"
        assert json.loads(trust.read_text())[str(target.resolve())] is False
        terminal.send(b"/trust clear\r")
        terminal.wait_for(b"Current project marked trust decision cleared.", timeout=30)
        assert str(target.resolve()) not in json.loads(trust.read_text())
        terminal.quit()


def verify_prompt_recall(host, tui, root, env, server):
    server.finish_response.set()
    command = [tui, "--rpi", host, "--registry", root / "recall-index.json"]
    with Terminal(command, root / "project", env) as terminal:
        terminal.wait_for(b"(fixture) parity-model", timeout=60)
        terminal.send(b"/?\r")
        terminal.wait_screen("/session, /resume")
        terminal.send(b"/commands\r")
        terminal.wait_screen("Search the visible transcript")
        terminal.send(b"/m alternate-mod\r")
        terminal.wait_for(b"fixture/alternate-model")
        terminal.send(b"\r")
        terminal.wait_screen("Model set to fixture/alternate-model")
        terminal.verify_current_model("alternate-model", shortcut=True)
        terminal.send(b"/think\r")
        terminal.wait_for(b"Off ")
        terminal.send(b"\x03")
        prompt = "tree fixture recall 输入"
        answer = f"Native branch response {prompt}".encode()
        for keys in (prompt.encode() + b"\r", b"\x1b[A\r"):
            offset = submit_running_prompt(terminal, server, keys)
            terminal.wait_for(answer, offset=offset, timeout=45)
            # Recall redisplays the previous identical reply before the second
            # answer arrives. Correlate completion with this submission only.
            terminal.wait_for(b"\x1b]7501;state=done:app=rpi-tui", offset=offset, visible=False)
        assert server.prompts[-2:] == [prompt, prompt], server.prompts[-2:]
        terminal.send("/find recall 输入\r".encode())
        terminal.wait_screen("Search: recall 输入")
        terminal.wait_screen("1/4")
        terminal.send(b"\r\r")
        terminal.wait_screen("2/4")
        terminal.send(b"\x03")

        # Open search before the final reply. Replacing the active page must
        # close the obsolete search, then /find must see the new reply at once.
        server.prompt_reply_release.clear()
        offset = len(terminal.output)
        try:
            terminal.send(b"tree fixture searchsample\r")
            terminal.wait_for(b"Working", offset=offset)
            # Working can precede insertion of the submitted user row. The
            # provider remains gated while the scroll document catches up.
            terminal.wait_screen("tree fixture searchsample")
            terminal.send(b"\x1b[102;6usearchsample")
            terminal.wait_screen("Search: searchsample")
            terminal.wait_screen("1/1")
        finally:
            server.prompt_reply_release.set()
        terminal.wait_for(b"\x1b]7501;state=done:app=rpi-tui", offset=offset, visible=False)
        terminal.send(b"/find searchsample\r")
        terminal.wait_screen("Search: searchsample")
        terminal.wait_screen("1/2")
        start = len(terminal.output)
        terminal.send(b"\x03")
        terminal.send(b"\x1b[200~discard this draft\x1b[201~")
        terminal.wait_for(b"discard this draft", offset=start)
        terminal.send(b"\x03/usage\r")
        terminal.wait_for(b"total tokens:", offset=start)
        terminal.send(b"\x03\x03")
        terminal.finish(0)
        terminal.assert_restored()


def verify_configured_keys(host, tui, root, env):
    settings = root / "agent/settings.json"
    original = settings.read_text()
    overrides = json.loads(original)
    overrides["keybindings"] = {
        "app.model.select": "f2",
        "app.clear": "f3",
        "app.exit": "f4",
        "app.interrupt": ["f5", "escape"],
    }
    settings.write_text("// Native settings allow line comments.\n" + json.dumps(overrides))
    project = root / "project"
    try:
        with Terminal([tui, "--rpi", host], project, env) as terminal:
            terminal.wait_for(b"(fixture) parity-model", timeout=60)
            terminal.send(b"/hotkeys\r")
            terminal.wait_screen("F2")
            terminal.wait_screen("Open model selector")
            terminal.wait_screen("F3")
            terminal.wait_screen("Clear the editor")
            mark = len(terminal.output)
            terminal.send(b"\x1bOQ")
            terminal.wait_for(b"Select model", offset=mark)
            # Rebinding interrupt affects the prompt, not the model picker.
            terminal.send(b"\x1b[15~alternate")
            terminal.wait_screen("> alternate")
            terminal.send(b"\x1b")
            terminal.wait_screen("Open model selector")
            terminal.send(b"\x1b[200~clear this draft\x1b[201~")
            terminal.wait_for(b"clear this draft", offset=mark)
            terminal.send(b"\x1bOR/usage\r")
            terminal.wait_for(b"total tokens:", offset=mark)
            terminal.send(b"\x1bOS")
            terminal.finish(0)
            terminal.assert_restored()
    finally:
        settings.write_text(original)


def verify_job_control(host, tui, root, env):
    # Give the interactive shell a controlling terminal. The TUI becomes a
    # separate foreground process group, so SIGTSTP can really stop it.
    launcher = (
        "import fcntl, os, termios; fcntl.ioctl(0, termios.TIOCSCTTY, 0); "
        "os.execv('/bin/bash', ['bash', '--noprofile', '--norc', '-i'])"
    )
    command = shlex.join([str(tui), "--rpi", str(host), "--registry", str(root / "suspend-index.json")])
    prompt = b"rpi-job-control> "
    with Terminal([sys.executable, "-c", launcher], root / "project", dict(env, PS1=prompt.decode())) as terminal:
        def shell_terminal_mode():
            path = root / "job-control-mode"
            mark = len(terminal.output)
            terminal.send(os.fsencode(f"stty -g > {shlex.quote(str(path))}") + b"\r")
            terminal.wait_for(prompt, offset=mark)
            return path.read_bytes()

        try:
            terminal.wait_for(prompt)
            original_mode = shell_terminal_mode()
            terminal.send(os.fsencode(command) + b"\r")
            terminal.wait_for(b"(fixture) parity-model", timeout=60)
            terminal.send(b"\x1b[200~draft across suspend\x1b[201~")
            terminal.wait_for(b"draft across suspend")
            mark = len(terminal.output)
            terminal.send(b"\x1a")
            terminal.wait_for(ALT_EXIT, offset=mark, visible=False)
            terminal.wait_for(b"Stopped", offset=mark)
            terminal.wait_for(prompt, offset=mark)
            assert shell_terminal_mode() == original_mode
            mark = len(terminal.output)
            terminal.send(b"fg\r")
            terminal.wait_for(ALT_ENTER, offset=mark, visible=False)
            terminal.wait_for(b"draft across suspend", offset=mark)
            terminal.send(b"\x03/quit\r")
            terminal.wait_for(prompt, offset=mark)
            # macOS revokes the controlling PTY when its session leader exits.
            assert shell_terminal_mode() == original_mode
            terminal.send(b"exit\r")
            terminal.finish(0)
        except BaseException:
            if terminal.process.poll() is None:
                terminal.process.send_signal(signal.SIGHUP)
            raise


def verify_user_shell(host, tui, root, env, server):
    command = [tui, "--rpi", host, "--registry", root / "shell-index.json",
               "--session-dir", root / "shell-sessions"]
    project = root / "project"
    env = dict(env, SSH_CONNECTION="terminal-clipboard-fixture")
    before = len(server.prompts)
    server.finish_response.set()
    with Terminal(command, project, env) as terminal:
        terminal.wait_for(b"(fixture) parity-model", timeout=60)
        for keys, output in (
            (b"!printf 'rpc-%s-shell\\n' visible; sleep 0.3\r", b"rpc-visible-shell"),
            (b"!!printf 'rpc-%s-shell\\n' private; for n in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24; "
             b"do printf 'rpc-hidden-%s\\n' \"$n\"; done; "
             b"i=0; while [ ! -f shell-continue ] && [ $i -lt 400 ]; do sleep 0.05; i=$((i+1)); done\r", b"rpc-hidden-24"),
        ):
            mark = len(terminal.output)
            terminal.send(keys)
            terminal.wait_for(b"\x1b]7501;state=working:", offset=mark, visible=False)
            terminal.wait_screen(output.decode())
            if output == b"rpc-hidden-24":
                from tui_screen import screen
                # The running card displays only the tail. Ctrl+O must expose
                # the first line before the final journal record arrives.
                lines, _ = screen(terminal.output, *terminal.size)
                assert not any("rpc-private-shell" in line for line in lines), lines
                terminal.send(b"\x0f")
                terminal.wait_screen("rpc-private-shell")
                # Release the child only after both live render states have
                # been checked, even under load or when a diff reuses cells.
                (project / "shell-continue").touch()
            terminal.wait_settled(offset=mark, state=b"idle")
            terminal.wait_screen("bashExecution:")
        terminal.send(b"\x14")
        terminal.send(b"/settings\r")
        terminal.wait_screen("true Hide thinking blocks")
        terminal.send(b"\x03")
        mark = len(terminal.output)
        terminal.send(b"!printf 'rpc-%s-shell\\n' running; sleep 30\r")
        terminal.wait_for(b"rpc-running-shell", offset=mark)
        terminal.wait_for(b"\x1b]7501;state=working:", offset=mark, visible=False)
        terminal.send(b"\x1b")
        terminal.wait_settled(offset=mark, state=b"idle")
        # The compact JSON record may wrap inside a field name. The persisted
        # cancellation flag is checked below after the session shuts down.
        terminal.wait_screen("rpc-running-shell")
        assert len(server.prompts) == before, server.prompts[before:]
        offset = submit_running_prompt(terminal, server, b"tree fixture shell context\r")
        answer = b"Native branch response tree fixture shell context"
        terminal.wait_for(answer, offset=offset)
        terminal.wait_settled(offset=terminal.output.find(answer, offset))
        terminal.send(b"\x18")
        terminal.wait_for(b"\x1b]52;c;" + base64.b64encode(answer) + b"\x07", visible=False, offset=offset)
        context = str(server.tree_requests[-1])
        assert "rpc-visible-shell" in context and "rpc-private-shell" not in context, context
        terminal.quit()
    session_id = json.loads((root / "shell-index.json").read_text())["sessions"][0]["sessionId"]
    transcript, = (root / "shell-sessions").rglob(f"*_{session_id}.jsonl")
    entries = [json.loads(line) for line in transcript.read_text().splitlines()]
    shells = [entry["message"]["data"] for entry in entries
              if entry.get("message", {}).get("role") == "bashExecution"]
    assert len(shells) == 3, shells
    assert shells[0]["exitCode"] == 0 and not shells[0]["excludeFromContext"], shells
    assert shells[1]["exitCode"] == 0 and shells[1]["excludeFromContext"], shells
    assert shells[2]["cancelled"], shells
    with Terminal([*command, "--session-id", session_id], project, env) as terminal:
        terminal.resize(55, 116)
        terminal.wait_for(b"rpc-private-shell", timeout=60)
        terminal.send(b"\x14")
        terminal.send(b"/settings\r")
        terminal.wait_screen("false Hide thinking blocks")
        terminal.send(b"\x03")
        terminal.send(b"\x04")
        terminal.finish(0)
        terminal.assert_restored()


def verify_editor_and_provider_management(host, tui, root, env, server):
    server.finish_response.set()
    editor = root / "external-fixture"
    original = root / "editor-original"
    editor.write_text('#!/bin/sh\ncat "$1" > "$RPI_FIXTURE_DRAFT"\nprintf "tree fixture external editor saved" > "$1"\n')
    editor.chmod(0o700)
    command = [tui, "--rpi", host, "--registry", root / "editor-provider-index.json"]
    env = dict(env, RPI_EXTERNAL_EDITOR=str(editor), RPI_FIXTURE_DRAFT=str(original))
    with Terminal(command, root / "project", env) as terminal:
        terminal.wait_for(b"(fixture) parity-model", timeout=60)
        terminal.send(b"\x1b[200~tree fixture original draft\x1b[201~")
        terminal.wait_for(b"tree fixture original draft")
        start = len(terminal.output)
        terminal.send(b"\x07")
        terminal.wait_for(ALT_EXIT, offset=start, visible=False, timeout=25)
        terminal.wait_for(ALT_ENTER, offset=start, visible=False, timeout=25)
        terminal.wait_for(b"external editor saved", offset=start, timeout=25)
        assert original.read_bytes() == b"tree fixture original draft"
        offset = submit_running_prompt(terminal, server, b"\r")
        answer = b"Native branch response tree fixture external editor saved"
        terminal.wait_for(answer, offset=offset, timeout=30)
        terminal.wait_settled(offset=terminal.output.find(answer, offset), timeout=30)

        mark = len(terminal.output)
        terminal.send(b"/provider add\r")
        terminal.wait_for("Provider id —".encode(), offset=mark)
        fields = [
            (b"OpenAI Completions", b"extra-fixture"),
            (b"Base URL", b"\x1b[B\x1b[A"),
            (b"API key", f"http://127.0.0.1:{server.server_port}/v1".encode()),
            (b"Model id", b"masked-provider-fixture-key"),
            (b"Model name", b"extra-model"),
        ]
        for next_field, value in fields:
            terminal.send(value + b"\r")
            terminal.wait_screen(next_field.decode())
        terminal.send(b"Extra fixture model\r")
        terminal.wait_screen('Added provider "extra-fixture"')
        terminal.wait_screen("restart rpi to use it.")
        models = root / "agent/models.json"
        added = json.loads(models.read_text())["providers"]["extra-fixture"]
        assert added["models"][0]["id"] == "extra-model"
        assert added["apiKey"] == "masked-provider-fixture-key"
        assert b"masked-provider-fixture-key" not in terminal.output[mark:]
        offset = len(terminal.output)
        terminal.send(b"/provider\r")
        terminal.wait_screen("- Remove provider")
        terminal.send(b"remove\r")
        terminal.wait_screen("Enter deletes")
        terminal.send(b"extra-fixture\r")
        terminal.wait_screen('Removed models.json configuration for provider "extra-fixture"')
        assert b"Reloading extensions" not in terminal.output[offset:]
        assert "extra-fixture" not in json.loads(models.read_text())["providers"]
        terminal.quit()


def verify_control_options(host, tui, root, env, server):
    server.finish_response.set()
    server.selected_controls = None
    command = [tui, "--rpi", host, "--registry", root / "options-index.json"]
    with Terminal(command, root / "project", env) as terminal:
        terminal.wait_for(b"(fixture) parity-model", timeout=60)
        terminal.send(b"/provider\r")
        terminal.wait_screen("2 model(s)")
        terminal.wait_screen("(current)")
        terminal.send(b"fixture\r")
        terminal.wait_screen("Provider switched to fixture (model parity-model)")
        terminal.wait_screen("Default saved.")
        terminal.send(b"/model\r")
        terminal.wait_for(b"Select model")
        terminal.send(b"no-model-with-this-name")
        terminal.wait_for(b"No matching items")
        model_at = len(terminal.output)
        terminal.send(b"\x7f" * len("no-model-with-this-name") + b"alternate-model")
        terminal.wait_for(b"fixture/alternate-model", offset=model_at)
        terminal.send(b"\r")
        terminal.verify_current_model("alternate-model")
        terminal.send(b"/settings\r")
        terminal.wait_for(b"Cycle scope")
        terminal.send(b"\x1b[B" * 3 + b"\r")
        terminal.wait_for(b"Enter toggles")
        terminal.send(b"alternate-model")
        terminal.wait_screen("[ ] alternate-model")
        terminal.send(b"\r")
        terminal.wait_screen("[x] alternate-model")
        terminal.send(b"\x03")
        terminal.wait_for(b"Ctrl+P cycle scope")
        assert json.loads((root / "agent/settings.json").read_text())["scopedModels"] == ["fixture/alternate-model"]
        offset = len(terminal.output)
        terminal.send(b"/model parity-model\r")
        terminal.verify_current_model("parity-model")
        offset = len(terminal.output)
        terminal.send(b"\x10")
        terminal.verify_current_model("alternate-model")
        offset = len(terminal.output)
        terminal.send(b"\x1b[Z")
        terminal.send(b"/thinking\r")
        terminal.wait_for(b"Off ", offset=offset)
        terminal.send(b"\r")
        terminal.send(b"/tools filter\r")
        terminal.wait_for(b"[x] read")
        no_tool_at = len(terminal.output)
        terminal.send(b"no-tool-with-this-name")
        terminal.wait_for(b"No matching items", offset=no_tool_at)
        tool_at = len(terminal.output)
        terminal.send(b"\x7f" * len("no-tool-with-this-name") + b"red")
        terminal.wait_for(b"[x] read", offset=tool_at)
        terminal.send(b"\x1b[D\r")
        terminal.wait_screen("[ ] read")
        terminal.send(b"a")
        terminal.wait_screen("> read")
        terminal.send(b"\x03")
        offset = submit_running_prompt(terminal, server, b"\x1b[200~tree fixture tools changed\x1b[201~\r")
        terminal.wait_for(b"Native branch response tree fixture tools changed", offset=offset)
        assert server.selected_controls is not None, "native provider never received the prompt"
        model, tools = server.selected_controls
        assert model == "alternate-model" and "read" not in tools, server.selected_controls
        terminal.wait_settled(offset=terminal.output.find(b"Native branch response tree fixture tools changed", offset), timeout=30)
        settings = root / "agent/settings.json"

        def set_default(row, choice, field, value):
            # Reopening settings can reuse the leading C from the previous
            # frame. Compare rendered cells, including text that was not resent.
            terminal.send(b"/settings\r")
            terminal.wait_screen("Cycle scope")
            terminal.send(b"\x1b[B" * row + b"\r")
            if row == 1:
                terminal.send(choice + b"\r")
            elif row == 2:
                terminal.send(b"\r")
            else:
                terminal.send(b"\r\x03")
            deadline = time.monotonic() + 30
            while time.monotonic() < deadline:
                terminal.receive(.1)
                if json.loads(settings.read_text()).get(field) == value:
                    return
            raise AssertionError(f"native default {field} did not persist as {value}")

        set_default(1, b"alternate-model", "defaultModel", "alternate-model")
        set_default(2, b"off", "defaultThinkingLevel", "off")
        set_default(1, b"parity-model", "defaultModel", "parity-model")
        set_default(14, None, "httpIdleTimeout", 30_000)
        terminal.send(b"/settings\r")
        terminal.wait_screen("Cycle scope")
        terminal.send(b"\x1b[B" * 6 + b" \x03")
        terminal.wait_screen("Cache miss notices enabled.")
        assert json.loads(settings.read_text())["showCacheMissNotices"] is True
        for label in ("warm", "miss"):
            content = f"tree fixture cache {label}".encode()
            offset = submit_running_prompt(terminal, server, content + b"\r")
            answer = b"Native branch response " + content
            terminal.wait_for(answer, offset=offset, timeout=30)
            terminal.wait_settled(offset=terminal.output.find(answer, offset), timeout=30)
        # Check the settled screen, including the native compact token count.
        terminal.wait_screen("Cache miss: 4.1K tokens re-billed")
        terminal.quit()


def verify_tool_picker_preserves_last_tool(host, tui, root, env, server):
    server.finish_response.set()
    server.selected_controls = None
    command = [tui, "--rpi", host, "--registry", root / "last-tool-index.json", "--tools", "read"]
    with Terminal(command, root / "project", env) as terminal:
        terminal.wait_for(b"(fixture) parity-model", timeout=60)
        terminal.send(b"/tools\r")
        terminal.wait_for(b"[x] read")
        terminal.send(b"read\r")
        terminal.wait_for(b"Keep at least one tool enabled")
        terminal.send(b"\x03")
        offset = submit_running_prompt(terminal, server, b"tree fixture tools changed\r")
        terminal.wait_for(b"Native branch response tree fixture tools changed", offset=offset)
        assert server.selected_controls is not None, "native provider never received the prompt"
        assert server.selected_controls[1] == ["read"], server.selected_controls
        terminal.quit()


def verify_loaded_resources(host, tui, root, env, server, version):
    skill_dir = root / "agent/skills/context-check"
    skill_dir.mkdir(parents=True)
    template_dir = root / "agent/prompts"
    template_dir.mkdir(parents=True, exist_ok=True)
    custom_theme = root / "agent/themes/Fixture.json"
    custom_theme.parent.mkdir(parents=True, exist_ok=True)
    custom_theme.write_text(json.dumps({"name": "Fixture", "colors": {"accent": "#1155aa"}}))
    skill = skill_dir / "SKILL.md"
    metadata = "---\nname: context-check\ndescription: Native fixture skill\n---\n"
    skill.write_text(metadata + "Private skill marker SNAPSHOT\n")
    (template_dir / "greet-fixture.md").write_text(
        "---\ndescription: Greeting template fixture\n---\nFixture rendered $1 / $2\n")
    server.resource_prompts = []
    server.finish_response.set()
    command = [tui, "--rpi", host, "--registry", root / "resources-index.json"]
    with Terminal(command, root / "project", env) as terminal:
        # Keep the version heading on screen even for longer release notes.
        terminal.resize(80, 132)
        terminal.wait_for(b"(fixture) parity-model", timeout=60)
        terminal.send(b"/version\r")
        terminal.wait_for(b"rpi-cli v", timeout=30)
        terminal.send(b"/hotkeys extended\r")
        terminal.wait_screen("Alt+Enter")
        terminal.wait_screen("Queue a follow-up")
        offset = len(terminal.output)
        terminal.send(b"/changelog\r")
        # The default view only includes the running host's latest release.
        terminal.wait_for(b"Recent Changes", offset=offset, timeout=30)
        terminal.wait_screen(version, after="Recent Changes")

        def expect_theme(theme):
            # Terminal diffs can reuse the "Theme set to" prefix. Check the
            # applied preference rather than the bytes of a partial repaint.
            deadline = time.monotonic() + 30
            while time.monotonic() < deadline:
                prefs = json.loads((root / "agent/settings.json").read_text())
                if prefs.get("theme") == theme:
                    return
                terminal.receive(0.1)
            assert prefs.get("theme") == theme, prefs.get("theme")

        terminal.send(b"/theme\r")
        terminal.wait_for(b"Monochrome", timeout=30)
        terminal.send(b"\x1b[B\x1b[B\r")
        expect_theme("monochrome")
        terminal.send(b"/theme light\r")
        expect_theme("light")
        terminal.send(b"/theme Fixture\r")
        expect_theme(str(custom_theme.resolve()))

        def submit(data):
            offset = submit_running_prompt(terminal, server, data)
            reply = b"Native model received the resource fixture."
            terminal.wait_for(reply, offset=offset, timeout=40)
            # A previous turn can have the same reply. Use this submission's
            # boundary even if its final status preceded the visible text.
            terminal.wait_for(b"\x1b]7501;state=done:app=rpi-tui", offset=offset,
                              visible=False, timeout=30)

        terminal.send(b"/skills\r")
        terminal.wait_for(b"Native fixture skill")
        assert b"Private skill marker" not in terminal.output, "inventory exposed a skill body"
        terminal.wait_screen("Invoke with: /skill:<name>")
        terminal.send(b"/context browse skills\r")
        terminal.wait_screen("Loaded skills")
        terminal.send(b"\r")
        terminal.wait_for(b"/skills context-check")
        skill.write_text(metadata + "Private skill marker LIVE-EDIT\n")
        submit(b"first instructions\r")
        complete_at = len(terminal.output)
        terminal.send(b"/skill:context-")
        terminal.wait_for("Native fixture skill".encode(), offset=complete_at, timeout=25)
        terminal.send(b"\x15")
        complete_at = len(terminal.output)
        terminal.send(b"/ctchk")
        # The popup may already show the same row from the earlier draft, and
        # the diff renderer then only patches the editor cells. Assert the
        # completion on screen instead of requiring the whole row in bytes.
        from tui_screen import screen
        deadline = time.monotonic() + 25
        while time.monotonic() < deadline:
            lines, _ = screen(terminal.output, *terminal.size)
            if (any("→ /skill:context-check" in line for line in lines)
                    and any(line.strip() == "/ctchk" for line in lines)):
                break
            terminal.receive(0.1)
        else:
            raise AssertionError(f"missing /skill:context-check completion: {lines!r}")
        submit(b"\t second instructions\r")
        complete_at = len(terminal.output)
        terminal.send("/greet-fix尾\x1b[D\t".encode())
        terminal.wait_for(b"ture", offset=complete_at, timeout=25)
        submit(b' "two words" last\r')
        terminal.send(b"/prompts\r")
        terminal.wait_screen("Greeting template fixture")
        terminal.send(b"\r")
        terminal.wait_screen("/template:greet-fixture")
        submit(b'"another phrase" tail\r')
        assert "Private skill marker SNAPSHOT" in server.resource_prompts[0]
        assert "first instructions" in server.resource_prompts[0]
        assert "Private skill marker LIVE-EDIT" in server.resource_prompts[1]
        assert "second instructions" in server.resource_prompts[1]
        assert server.resource_prompts[2] == '/greet-fixture "two words" last', server.resource_prompts[2]
        assert "Fixture rendered another phrase / tail" in server.resource_prompts[3]
        start = len(terminal.output)
        terminal.send(b"/login\r")
        terminal.wait_screen("Log in to provider")
        terminal.send(b"anthropic\r")
        terminal.wait_for(b"API key for anthropic", timeout=30)
        key = b"masked-fixture-value"
        terminal.send(key)
        terminal.receive(.2)
        assert key not in terminal.output[start:], "credential was echoed to the terminal"
        terminal.send(b"\r")
        terminal.wait_for(b"Saved credentials for anthropic", timeout=30)
        auth = root / "agent/auth.json"
        assert key in auth.read_bytes()
        terminal.wait_screen("Reloaded ", after="Saved credentials for anthropic", timeout=45)
        terminal.send(b"/logout anthropic\r")
        terminal.wait_screen("Removed saved credentials for anthropic")
        assert "anthropic" not in json.loads(auth.read_text())
        terminal.wait_screen("Reloaded ", after="Removed saved credentials for anthropic", timeout=45)
        assert key not in terminal.output, "credential leaked in a rendered event"
        server.ask_now.set()
        for prompt, steps, expected in [
            (b"batch dialog fixture", [(b"Space toggle", b" \x1b[B\x1b[B "),
                                      (b"Enter submit", b"typed fixture response")],
             ["First item", "Third item", "typed fixture response"]),
            (b"confirm dialog fixture", [(b"Enter select", b"\x1b[B")], ["Declined: Confirm fixture action"]),
        ]:
            start = len(terminal.output)
            terminal.send(prompt + b"\r")
            for marker, answer in steps:
                terminal.wait_for(marker, offset=start, timeout=40)
                start = len(terminal.output)
                terminal.send(answer + b"\r")
            terminal.wait_for(TAIL.encode(), offset=start, timeout=40)
            end = terminal.output.find(TAIL.encode(), start)
            terminal.wait_settled(offset=end, timeout=30)
            assert all(value in server.answers[-1] for value in expected), server.answers[-1]
        terminal.quit()


def verify_tree_reload(host, tui, root, env, server):
    server.finish_response.set()
    marker = "Live RPC reload fixture system prompt"
    context_path = root / "agent/APPEND_SYSTEM.md"
    with Terminal([tui, "--rpi", host, "--registry", root / "tree-index.json"],
                  root / "project", dict(env, SSH_CONNECTION="terminal-clipboard-fixture")) as terminal:
        # /context truncates long absolute paths. Keep the file name visible
        # even when the runner supplies a long temporary directory.
        terminal.resize(38, max(116, len(str(context_path)) + 12))
        terminal.wait_for(b"(fixture) parity-model", timeout=60)

        def prompt(label):
            text = "tree fixture " + label
            offset = submit_running_prompt(terminal, server, b"\x1b[200~" + text.encode() + b"\x1b[201~\r")
            answer = f"Native branch response {text}".encode()
            terminal.wait_screen(answer.decode(), timeout=40)
            terminal.wait_settled(offset=len(terminal.output))

        prompt("initial history")
        assert not any(marker in str(message["content"]) for message in server.tree_requests[-1])
        terminal.send(b"/usage\r")
        terminal.wait_for(b"total tokens: 15")
        terminal.send(b"/copy\r")
        encoded = base64.b64encode(b"Native branch response tree fixture initial history")
        terminal.wait_for(b"\x1b]52;c;" + encoded + b"\x07", visible=False)
        context_path.write_text(marker)
        terminal.send(b"/trust yes\r")
        terminal.wait_for(b"project marked trusted")
        terminal.send(b"/reload\r")
        terminal.wait_for(b"plugin(s),", timeout=110)
        terminal.send(b"/context\r")
        terminal.wait_for("Context — loaded resources".encode())
        terminal.wait_for(b"APPEND_SYSTEM.md")
        terminal.send(b"\x03")
        for label in ("second", "third", "fourth", "discarded tip"):
            prompt(label)
        assert any(message["role"] == "system" and marker in str(message["content"])
                   for message in server.tree_requests[-1])

        terminal.send(b"\x1b")
        time.sleep(.12)
        terminal.send(b"\x1b")
        terminal.wait_for(b"Session tree", timeout=30)
        terminal.wait_screen("(current)", timeout=30)
        terminal.send(b"\x1b[5~")
        terminal.wait_screen("initial history", timeout=30)
        terminal.send(b"initial history\r")
        terminal.wait_for(b"Moved to the selected session entry", timeout=30)
        prompt("new branch")
        user_messages = [message["content"] for message in server.tree_requests[-1]
                         if message["role"] == "user"]
        assert "tree fixture initial history" in user_messages, user_messages
        assert "tree fixture discarded tip" not in user_messages, user_messages
        terminal.quit()


def verify_signal_cleanup(host, tui, root, env, *, hangup=False):
    wrapper = root / "record-native-pid"
    pid_file = root / "native.pid"
    wrapper.write_text('#!/bin/sh\nprintf "%s\\n" "$$" > "$TEST_RPC_PID"\nexec "$TEST_RPI" "$@"\n')
    wrapper.chmod(0o700)
    env = dict(env, TEST_RPC_PID=str(pid_file), TEST_RPI=str(host))
    with Terminal([tui, "--rpi", wrapper], root / "project", env) as terminal:
        terminal.wait_for(b"(fixture) parity-model", timeout=60)
        pid = int(pid_file.read_text())
        terminal.wait_for(b"\x1b]7501;state=idle", visible=False, timeout=20)
        if hangup:
            # No controlling tty or SIGHUP. The reader must detect a closed
            # master and report input failure even when stderr is gone too.
            terminal.send(b"before-hangup")
            terminal.wait_screen("before-hangup")
            os.close(terminal.master)
            terminal.master = None
            assert terminal.process.wait(timeout=10) == 1
        else:
            terminal.process.send_signal(signal.SIGTERM)
            terminal.finish(0)
            terminal.assert_restored()
            assert b"\x1b]7501;state=clear" in terminal.output
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return
    raise AssertionError(f"native RPC child {pid} survived frontend shutdown")


def verify_linux_host_area(host, tui, root, env):
    project = root / "project"
    area = "tui-fixture"
    endpoint = root / "agent" / "local-host-v1" / f"area-{area}" / "rpc.sock"
    with subprocess.Popen([host, "__rpi_local_host", area], cwd=project, env=env,
                          stdout=subprocess.DEVNULL, stderr=subprocess.PIPE) as daemon:
        try:
            deadline = time.monotonic() + 30
            while not endpoint.exists() and time.monotonic() < deadline and daemon.poll() is None:
                time.sleep(.02)
            assert endpoint.exists(), "native Host did not start"
            command = [tui, "--rpi", host, "--host-socket", endpoint,
                       "--session-dir", root / "sessions"]
            with Terminal(command, project, env) as terminal:
                terminal.wait_for(b"(fixture) parity-model", timeout=60)
                terminal.quit()
            assert daemon.poll() is None, "TUI shutdown stopped the shared Host"
        finally:
            if daemon.poll() is None:
                daemon.terminate()
                daemon.wait(timeout=10)


def verify_macos_host_area(host, tui, root, env, server, *, tree=False, installed=False):
    area = "qa"
    agent_dir = Path(env["RPI_CODING_AGENT_DIR"])
    config = agent_dir / "hosts" / area / "host.json"
    settings = agent_dir / "host.json"
    settings.write_text(json.dumps({"defaultArea": area, "defaultTerminal": installed, "areas": {area: {"tools": ["ask_user"]}}}))
    settings.chmod(0o600)
    command = f"{host} host __supervisor --config {config}"

    def supervisors():
        listing = subprocess.check_output(["ps", "-axww", "-o", "pid=", "-o", "command="], text=True)
        entries = (line.split(maxsplit=1) for line in listing.splitlines())
        return [int(entry[0]) for entry in entries if len(entry) == 2 and entry[1] == command]

    server.ask_now.set()
    server.finish_response.set()
    answers = len(server.answers)
    try:
        frontend = [tui, "--rpi", host, "--host-area", area]
        if installed:
            # An initialized default area must already exist for plain rpi to join it.
            info_command = [host, f"--native-host={area}", "--mode", "json"]
            before = json.loads(subprocess.check_output(info_command, cwd=root / "project", env=env, timeout=75))
            frontend = [host]
        with Terminal(frontend, root / "project", env) as terminal:
            terminal.wait_for(b"(fixture) parity-model", timeout=60)
            if installed:
                terminal.wait_for(b"(fixture) parity-model", timeout=30)
            terminal.send(b"/model alternate-model\r")
            terminal.verify_current_model("alternate-model")
            terminal.send(b"/name Named Host fixture session\r")
            terminal.wait_for(b'Session renamed to "Named Host fixture session".', timeout=30)
            terminal.send(b"/export html\r")
            terminal.wait_for(b"Exported session to", timeout=30)
            assert (root / "project/rpi-Named Host fixture session.html").is_file()
            terminal.send(b"named Host question fixture\r")
            terminal.wait_for(b"Enter select", timeout=60)
            terminal.send(b"1\r")
            terminal.wait_for(TAIL.encode(), timeout=40)
            if tree:
                answer_at = terminal.output.find(TAIL.encode())
                terminal.wait_settled(offset=answer_at, timeout=30)
                chooser_at = len(terminal.output)
                terminal.send(b"/tree\r")
                terminal.wait_for(b"named Host question fixture", offset=chooser_at, timeout=30)
                terminal.send(b"named Host question fixture\r")
                terminal.wait_for(b"Moved to the selected session entry", timeout=30)
            terminal.quit()
        assert any("First fixture" in answer for answer in server.answers[answers:])
        assert supervisors(), "TUI shutdown stopped the named Host"
        if installed:
            after = json.loads(subprocess.check_output(info_command, cwd=root / "project", env=env, timeout=30))
            assert all(before[k] == after[k] for k in ("hostId", "agentId", "sessionId", "sessionPath"))
            assert b"named Host question fixture" in Path(after["sessionPath"]).read_bytes()
            print("PASS plain rpi attached to the existing macOS default Host and session", flush=True)
    finally:
        for pid in supervisors():
            try:
                os.kill(pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
        deadline = time.monotonic() + 20
        while supervisors() and time.monotonic() < deadline:
            time.sleep(.1)
        assert not supervisors(), "fixture Host supervisor failed to exit"


def verify_extension_ui(host, tui, extension, root, env, server):
    server.finish_response.set()
    server.prompt_reply_release.clear()
    installed = root / "agent/extensions" / extension.name
    shutil.copyfile(extension, installed)
    try:
        with Terminal([tui, "--rpi", host, "--registry", root / "extension-ui-index.json"],
                      root / "project", env) as terminal:
            terminal.wait_for(b"(fixture) parity-model", timeout=60)
            terminal.send(b"/rpc_ui_fixture\r")
            terminal.wait_for(b"Fixture footer active", timeout=30)
            terminal.wait_for(b"Fixture native notification", timeout=30)
            terminal.wait_for(b"Working", timeout=30)
            server.prompt_reply_release.set()
            reply = b"Native branch response tree fixture editor bridge"
            terminal.wait_for(reply, timeout=35)
            terminal.wait_settled(offset=terminal.output.find(reply), timeout=30)
            terminal.send(b"/rpc_ui_fixture editor\r")
            terminal.wait_for(b"prefilled editor fixture", timeout=30)
            terminal.send(b"\r")
            terminal.wait_for(b"Fixture accepted prefilled editor fixture", timeout=30)
            terminal.send(b"/rpc_ui_fixture input\r")
            terminal.wait_for(b"Fixture input", timeout=30)
            terminal.send(b"standalone input fixture\r")
            terminal.wait_for(b"Fixture accepted standalone input fixture", timeout=30)
            end_of_dialog=len(terminal.output)
            terminal.send(b"\x1b[18~")  # F7 is claimed by the SDK fixture.
            terminal.send(b"/models\r")
            terminal.send(b"/model\r")
            terminal.wait_for(b"Select model",offset=end_of_dialog,timeout=30)
            terminal.send(b"\x03")
            terminal.send(b"/rpc_ui_fixture count")
            terminal.wait_for(b"Native fixture candidate",offset=end_of_dialog,timeout=30)
            terminal.send(b"\t\r")
            terminal.wait_for(b"Fixture input claimed 1 selector opened",offset=end_of_dialog,timeout=30)
            counts=CONTROL.sub(b"",terminal.output[end_of_dialog:])
            match=re.search(rb"selector opened (\d+) closed (\d+)", counts)
            assert match and int(match[1]) == int(match[2]) > 0, counts[-800:]
            offset = len(terminal.output)
            terminal.send(b"tree fixture transform\r")
            terminal.wait_for(b"Display-only fixture transformation",timeout=40)
            terminal.wait_for(b"\x1b]7501;state=done:", offset=offset, visible=False)
            terminal.send(b"/rpc_ui_fixture history\r")
            terminal.wait_for(b"Rendered native entry fixture",timeout=30)
            (root / "project" / "completion-fixture-document.txt").write_text("fixture")
            terminal.send(b"tree fixture path @completion-fixture-doc")
            terminal.wait_for(b"completion-fixture-document.txt",timeout=30)
            offset = len(terminal.output)
            terminal.send(b"\t\r")
            terminal.wait_for(b"Native branch response tree fixture path @completion-fixture-document.txt",timeout=35)
            # The reply can paint before settlement retires the previous notices.
            terminal.wait_for(b"\x1b]7501;state=done:", offset=offset, visible=False)
            terminal.send(b"/rpc_ui_fixture panels\r")
            terminal.wait_for(b"Native passive panel contents", timeout=30)
            terminal.send(b"/rpc_ui_fixture pet\r")
            terminal.wait_for(b"Pet-Acceptance",timeout=30)
            terminal.send(b"/rpc_ui_fixture pet-off\r")
            terminal.wait_screen("Restored transcript")
            terminal.send(b"/rpc_ui_fixture side\r")
            terminal.wait_for(b"Enter ask", timeout=30)
            offset = len(terminal.output)
            terminal.send(b"tree fixture independent side turn\r")
            terminal.wait_for(b"Independent side reply from loopback model", offset=offset, timeout=40)
            terminal.send(b"\x1b")
            # Wait for the full-width transcript before sending a main command.
            terminal.wait_screen("Native branch response tree fixture path @completion-fixture-document.txt")
            before = set((root / "project").glob("*.md"))
            offset = len(terminal.output)
            terminal.send(b"/export md\r")
            terminal.wait_for(b"Exported session to", offset=offset)
            [export] = set((root / "project").glob("*.md")) - before
            saved = export.read_bytes()
            assert b"independent side turn" not in saved
            assert b"Native branch response tree fixture transform" in saved and b"Display-only fixture transformation" not in saved
            terminal.send(b"/rpc_ui_fixture status-clear\r")
            terminal.wait_for(b"Fixture footer cleared", timeout=30)
            terminal.quit()
        with Terminal([tui,"--rpi",host,"--registry",root / "extension-ui-index.json","--continue"],root / "project",env) as terminal:
            terminal.wait_for(b"Rendered native entry fixture",timeout=60)
            terminal.wait_for(b"Display-only fixture transformation",timeout=30)
            terminal.quit()
    finally:
        server.prompt_reply_release.set()
        installed.unlink()


def verify_launch_and_scope(host, tui, root, env, server, extension=None):
    shared = root / "parity-shared-history"
    registry = root / "parity-scope-index.json"
    projects = [root / "project", root / "catalog project two"]
    (projects[1] / ".rpi").mkdir(parents=True, exist_ok=True)
    (projects[1] / ".rpi/settings.json").write_text(json.dumps({"editorPaddingX": 3}))
    server.prompt_reply_release.set()
    server.finish_response.set()
    command = [tui, "--rpi", host, "--registry", registry, "--session-dir", shared]
    ids = []
    for index, project in enumerate(projects):
        args = [*command, "--thinking", "low", "--system-prompt", "Scoped startup marker",
                "--append-system-prompt", "Appended startup marker", "--api-key", "loopback-credential-fixture"]
        with Terminal(args, project, env) as terminal:
            terminal.wait_for(b"(fixture) parity-model", timeout=60)
            text = f"tree fixture scoped workspace {index}"
            terminal.send(text.encode() + b"\r")
            terminal.wait_for(f"Native branch response {text}".encode(), timeout=45)
            assert server.private_key_seen, "native provider did not receive the per-child credential"
            assert any("Scoped startup marker" in str(m["content"]) and "Appended startup marker" in str(m["content"]) for m in server.tree_requests[-1] if m["role"] == "system")
            terminal.quit()
        paths = [p for p in shared.rglob("*.jsonl") if p.name.endswith(tuple(f"_{r['sessionId']}.jsonl" for r in json.loads(registry.read_text())["sessions"]))]
        ids.append(next(json.loads(p.read_text().splitlines()[0])["id"] for p in paths if Path(json.loads(p.read_text().splitlines()[0])["cwd"]).resolve() == project.resolve()))
    with Terminal([*command, "--resume"], projects[0], env) as terminal:
        terminal.wait_for(b"Tab: all projects")
        terminal.send(b"\t")
        terminal.wait_screen("tree fixture scoped workspace 1")
        terminal.send(ids[1].encode() + b"\r")
        terminal.wait_for(b"Native branch response tree fixture scoped workspace 1", timeout=60)
        terminal.send(b"workspace-padding")
        terminal.wait_screen("   workspace-padding")
        terminal.send(b"\x15/trust no\r")
        terminal.wait_for(b"Current project marked untrusted")
        assert json.loads((root / "agent/trust.json").read_text())[str(projects[1].resolve())] is False
        terminal.quit()
    with Terminal([*command, "--session", ids[1]], projects[0], env) as terminal:
        terminal.wait_for(b"Native branch response tree fixture scoped workspace 1", timeout=60)
        terminal.send(b"denied-padding")
        terminal.wait_screen("denied-padding")
        from tui_screen import screen
        assert " denied-padding" in screen(terminal.output, *terminal.size)[0]
        terminal.send(b"\x15")
        terminal.quit()
    if extension is not None:
        # The stdio launcher must release the target writer before its RPC
        # child restores that very transcript.
        with Terminal([host,"--local-only","--extension",extension,"--tui","--session-dir",shared,"--session-id",ids[0]],projects[0],env) as terminal:
            terminal.wait_for(b"Native branch response tree fixture scoped workspace 0",timeout=60)
            terminal.quit()
    registry_bytes = registry.read_bytes()
    assert b"loopback-credential-fixture" not in registry_bytes
    # A more recent header-only launcher must not hide the last real session.
    with Terminal(command, projects[0], env) as terminal:
        terminal.wait_for(b"(fixture) parity-model")
        terminal.quit()
    filename = next(shared.rglob(f"*_{ids[1]}.jsonl"))
    for selector in (["--continue"], ["--session", ids[1]], ["--session", filename.name],
                     ["--session", filename.stem], ["--fork", ids[1]]):
        with Terminal([*command,*selector], projects[0],env) as terminal:
            terminal.wait_for(b"Native branch response tree fixture scoped workspace 1", timeout=60)
            terminal.quit()
    # Exact resource startup performs the native project's trust check.
    subprocess.run([host,"trust","yes"],cwd=projects[0],env=env,check=True,capture_output=True)
    exact = root / "exact-terminal-resources.json"
    exact.write_text(json.dumps({"version":1,"tools":{"mode":"none"}}))
    with Terminal([*command,"--resource-config",exact],projects[0],env) as terminal:
        terminal.wait_for(b"(fixture) parity-model", timeout=60)
        terminal.send(b"!echo unintended\r")
        terminal.wait_for(b"require an owned local session with shell support")
        terminal.send(b"\x03/quit\r")
        terminal.finish(0)
    transition = root / "terminal-transition.json"
    request = {"version":1,"operation_id":"terminal-cas","expected":{"revision":0,"fingerprint":None},"target":json.loads(exact.read_text())}
    transition.write_text(json.dumps(request))
    transitioned = [tui,"--rpi",host,"--registry",root/"independent-transition-index.json","--session-dir",shared,"--session-id",ids[0],"--resource-transition",transition]
    for _ in range(2):
        with Terminal(transitioned,projects[0],env) as terminal:
            terminal.wait_for(b"Native branch response tree fixture scoped workspace 0", timeout=60)
            terminal.quit()
    request["operation_id"] = "terminal-stale"
    transition.write_text(json.dumps(request))
    with Terminal(transitioned,projects[0],env) as terminal:
        terminal.finish(1)
        assert b"CAS expectation" in terminal.output or b"stale" in terminal.output
    for flag in ("--mini", "--no-session"):
        marker = root / (flag + "-registry.json")
        before = set((projects[0] / ".rpi/sessions").rglob("*.jsonl"))
        with Terminal([tui,"--rpi",host,flag,"--registry",marker],projects[0],env) as terminal:
            terminal.wait_for(b"(fixture) parity-model", timeout=60)
            terminal.send(b"tree fixture ephemeral\r")
            terminal.wait_for(b"Native branch response tree fixture ephemeral",timeout=40)
            terminal.quit()
        assert not marker.exists() and set((projects[0] / ".rpi/sessions").rglob("*.jsonl")) == before


def verify_long_history(tui, root, env):
    launcher = root / "history-rpc-fixture"
    launcher.write_text(f"#!{sys.executable}\n" + """
import json
import sys

rows = [{"role": "user", "entryId": str(i), "content": (
    "oldest paged message" if i == 0 else f"native message {i}")}
    for i in range(81)]
# Parallel calls split across the 50-message boundary. The user and
# assistant on the older page must not be mounted on the latest page.
rows[30] = {"role":"assistant", "entryId":"30", "content":[
    {"type":"toolCall", "id":f"call-{i}", "name":"read", "arguments":{"path":f"source{i}.md"}}
    for i in (31, 32)]}
for i in (31, 32):
    rows[i] = {"role":"toolResult", "entryId":str(i), "toolCallId":f"call-{i}",
               "toolName":"read", "content":"page result"}
print(json.dumps({"type": "ready", "protocol": "rpi",
                  "supportedCommands": ["get_messages", "get_state", "stop"]}), flush=True)
for line in sys.stdin:
    request = json.loads(line)
    cmd = request["type"]
    if cmd == "get_messages":
        before = request.get("beforeId")
        end = int(before) if before is not None else len(rows)
        start = max(0, end - request["limit"])
        page = rows[start:end]
        data = {"messages": page, "total": len(rows), "leafId": "80", "hasMore": start > 0,
                "firstId": page[0]["entryId"], "lastId": page[-1]["entryId"], "beforeId": before}
    elif cmd == "get_state":
        data = {"provider": "fixture", "model": "history-model"}
    else:
        break
    print(json.dumps({"type": "response", "id": request["id"], "command": cmd,
                      "success": True, "data": data}), flush=True)
""")
    launcher.chmod(0o700)
    with Terminal([tui, "--rpi", launcher, "--registry", root / "history-index.json",
                   "--tui-mode", "regular"], root / "project", env) as terminal:
        terminal.wait_for(b"(fixture) history-model", timeout=45)
        terminal.wait_for(b"source31.md")
        terminal.wait_for(b"source32.md")
        assert b"oldest paged message" not in terminal.output
        terminal.send(b"/history older\r")
        terminal.wait_for(b"oldest paged message", timeout=25)
        terminal.quit()


def verify_remote_server(host, tui, extension, root, env, server, *, queue_drafts=False):
    token = "local-tui-fixture-token"
    log = root / "rpc-server.log"
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    address = f"127.0.0.1:{port}"
    with log.open("wb") as output, subprocess.Popen(
        [host, "--extension", extension, "--server", f"--port={port}", f"--token={token}"],
        stdin=subprocess.PIPE, stdout=output, stderr=output, cwd=root / "project",
        env=dict(env, RPI_RPC_LOCAL_USER_SHELL="1"),
    ) as daemon:
        try:
            deadline = time.monotonic() + 40
            while "tcp server started:" not in log.read_text(errors="replace"):
                if daemon.poll() is not None or time.monotonic() >= deadline:
                    raise AssertionError(log.read_text(errors="replace")[-2000:])
                time.sleep(.05)
            # A client's local suggestion opt-in must never apply to mirrored turns.
            marker = root / "remote-suggestion-started"
            probe = root / "suggestion-probe"
            probe.write_text(f"#!/bin/sh\ntouch {shlex.quote(str(marker))}\n")
            probe.chmod(0o700)
            client = dict(env, RPI_SERVER_TOKEN=token, RPI_PROMPT_SUGGEST="1",
                          RPI_PROMPT_SUGGEST_RPI_BIN=str(probe))
            with Terminal([tui, "--connect", address], root / "project", client) as terminal:
                terminal.wait_for(b"(fixture) parity-model", timeout=60)
                server.finish_response.set()
                terminal.send(b"tree fixture remote suggestion\r")
                terminal.wait_for(b"Native branch response tree fixture remote suggestion")
                terminal.wait_for("↑10 ↓5".encode())
                terminal.send(b"/name TCP fixture session\r")
                terminal.wait_for(b'Session renamed to "TCP fixture session".', timeout=30)
                terminal.send(b"/export md\r")
                terminal.wait_for(b"Exported session to", timeout=30)
                assert (root / "project/rpi-TCP fixture session.md").read_text().startswith("# Session")
                terminal.send(b"/models\r")
                terminal.wait_for(b"fixture/alternate-model", timeout=25)
                terminal.quit()
            assert not marker.exists(), "remote turn started a local suggestion process"
            if queue_drafts:
                verify_abort_reclaims_images(host, tui, root, dict(env, RPI_SERVER_TOKEN=token), server,
                                             remote=address)
                print("PASS authenticated TCP recovers image drafts exceeding the server event frame", flush=True)
            with socket.create_connection(("127.0.0.1", port), timeout=30) as rpc, rpc.makefile("rb") as responses:
                def call(request_id, method, **params):
                    request = dict(id=request_id, method=method, params=params, jsonrpc="2.0")
                    rpc.sendall(json.dumps(request).encode() + b"\n")
                    while True:
                        reply = json.loads(responses.readline())
                        if reply.get("method") == "event":
                            events.append(reply["params"]["event"])
                        if reply.get("id") == request_id:
                            assert "error" not in reply, reply
                            return reply["result"]

                events = []
                call(1, "authenticate", token=token)
                sessions = call(2, "list_sessions")
                assert sessions == [] or sessions.get("sessions") == [], sessions
                session_id = call(3, "start_session")["sessionId"]
                try:
                    call(4, "subscribe", sessionId=session_id)
                    request = {"type": "run_user_shell", "id": "shell-capability", "command": ":"}
                    call(5, "send", sessionId=session_id, command=request)
                    event = next((event for event in events if event.get("id") == request["id"]), None)
                    while event is None:
                        candidate = json.loads(responses.readline()).get("params", {}).get("event", {})
                        if candidate.get("id") == request["id"]:
                            event = candidate
                    assert event["success"] is False and "unavailable" in event["error"], event
                finally:
                    call(6, "stop_session", sessionId=session_id)
        finally:
            if daemon.poll() is None:
                daemon.terminate()
                daemon.wait(timeout=10)


def configure_installed_case(root, installed_root, server, version):
    env = configure(root, server.server_port, version)
    shutil.copyfile(installed_root / "agent/native-packages.json", root / "agent/native-packages.json")
    shutil.copytree(installed_root / "agent/extensions", root / "agent/extensions")
    return env


def verify_installed_workspace(host, fixture, root, env, server):
    other = root / "other"
    other.mkdir()
    shutil.copyfile(fixture, root / "agent/extensions" / fixture.name)
    env = dict(env, RPI_TUI_FIXTURE_CWD=str(other), RPI_CODING_AGENT_SESSION_DIR=str(root / "sessions"))
    project = root / "project"
    with Terminal([host], project, env) as terminal:
        terminal.wait_for(b"(fixture) parity-model", timeout=45)
        server.finish_response.set()
        terminal.send(b"tree fixture workspace handoff\r")
        terminal.wait_for(b"Native branch response tree fixture workspace handoff")
        terminal.quit()
    assert (other / "fixture-ran").is_file(), "working-directory fixture did not run"
    journal, = (path for path in (root / "sessions").rglob("*.jsonl")
                if not path.name.endswith(".progress.jsonl"))
    with journal.open() as handle:
        assert Path(json.loads(handle.readline())["cwd"]) == project


def verify_installed_default(host, tui, extension, root, server, version, installer_tests, cwd_extension):
    import installed_release
    env = configure(root, server.server_port, version)
    agent, project, sessions = (root / name for name in ("agent", "project", "sessions"))
    library = installed_release.install(root, extension, installer_tests, env)
    settings = agent / "settings.json"
    settings.write_text(json.dumps(dict(json.loads(settings.read_text()), sessionDir=str(sessions))))

    # Exercise discovery rather than forcing support. A reply after the old
    # 150 ms deadline must not become part of the first submitted prompt.
    probe_env = env.copy()
    probe_env.pop("RPI_PROGRAM_STATUS", None)
    # A remote shell may know only the SSH tty, not the local terminal app.
    probe_env["SSH_TTY"] = "/dev/pts/fixture"
    with Terminal([host], project, probe_env) as terminal:
        terminal.wait_for(b"\x1b]7501;?\x1b\\", visible=False, timeout=45)
        time.sleep(0.4)
        terminal.send(b"\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x1b\\")
        terminal.wait_for(b"(fixture) parity-model", timeout=45)
        assert (ALT_ENTER in terminal.output) == (sys.platform != "darwin")
        assert b"\x1b[7m   \x1b[27m" in terminal.output, "expected full-cell logo strokes over SSH"
        assert "███".encode() not in terminal.output, "block glyphs can leave gaps between lines"
        server.finish_response.set()
        # Single-write input through plain rpi, with the actual installer
        # layout. The selected path must not submit the unfinished draft.
        (project / "中文示例.md").touch()
        terminal.send("查 @中文x\x1b[D\x1b[B\r".encode())
        terminal.wait_screen("查 @中文示例.md", timeout=10)
        assert not server.prompts, server.prompts
        terminal.send(b"\x15")
        working = b"\x1b]7501;state=working:app=rpi-tui\x1b\\"
        done = b"\x1b]7501;state=done:app=rpi-tui\x1b\\"
        offset = len(terminal.output)
        server.prompt_reply_release.clear()
        try:
            terminal.send(b"tree fixture installed default\r")
            terminal.wait_for(working, offset=offset, visible=False, timeout=25)
            offset = len(terminal.output)
        finally:
            server.prompt_reply_release.set()
        # The status report and transcript may appear in either order.
        terminal.wait_for(b"Native branch response tree fixture installed default", offset=offset, timeout=40)
        terminal.wait_for(done, offset=offset, visible=False, timeout=30)
        server.echo_input = True
        try:
            offset = len(terminal.output)
            terminal.send(b"!printf literal-installed\x1b\r")
            terminal.wait_screen("Received input [!printf literal-installed]", timeout=10)
            terminal.wait_for(done, offset=offset, visible=False, timeout=30)
            assert server.prompts == ["tree fixture installed default", "!printf literal-installed"]
        finally:
            server.echo_input = False
        terminal.quit()
        assert b"Goodbye!" in terminal.output and b"--session-dir " in terminal.output
        print("PASS installed path selection, literal Alt+Enter and exit hint", flush=True)
    saved = set(sessions.rglob("*.jsonl"))
    histories = {path for path in saved if not path.name.endswith(".progress.jsonl")}
    assert len(histories) == 1, histories
    for n in range(257):
        (sessions / f"other-{n}").mkdir()
    for selector in (["--session", next(iter(histories))], ["--continue"]):
        with Terminal([host, *selector, "--tui-mode=regular"], project, env) as terminal:
            terminal.wait_for(b"Native branch response tree fixture installed default", timeout=45)
            terminal.wait_for(b"(fixture) parity-model")
            assert ALT_ENTER not in terminal.output
            terminal.quit()
    assert set(sessions.rglob("*.jsonl")) == saved

    recovery = root / "recovery"
    recovery_env = configure_installed_case(recovery, root, server, version)
    verify_pending_resume(host, tui, recovery, recovery_env, server, installed=True)
    print("PASS installed frontend automatically resumes a crashed run through --continue", flush=True)

    if cwd_extension is not None:
        workspace = root / "workspace-handoff"
        workspace_env = configure_installed_case(workspace, root, server, version)
        verify_installed_workspace(host, cwd_extension, workspace, workspace_env, server)
        print("PASS installed frontend keeps the selected workspace after plugin registration", flush=True)

    if sys.platform == "darwin":
        verify_macos_host_area(host, None, root, env, server, installed=True)
        assert set(sessions.rglob("*.jsonl")) == saved
        (agent / "host.json").unlink()  # exercise ordinary local startup below

    # The corrupt side index stays intact and fallback creates no launcher journal.
    index = root / "home/.rpi-tui/sessions.json"
    intact = index.read_bytes()
    index.write_bytes(b"{")
    with Terminal([host], project, env) as terminal:
        terminal.wait_for(b"interactive TUI", timeout=45)
        terminal.send(b"/quit\r")
        terminal.finish(0)
    assert index.read_bytes() == b"{"
    assert len([p for p in sessions.rglob("*.jsonl") if not p.name.endswith(".progress.jsonl")]) == 2
    index.write_bytes(intact)

    # Check the explicit rollback, loader rejection, and stale registry entries.
    for fallback in ("explicit", "unloadable", "missing"):
        args = ["--native-tui"] if fallback == "explicit" else []
        if fallback == "unloadable":
            backup = root / "installed-library.backup"
            library.rename(backup)
            library.write_bytes(b"not a native extension")
        elif fallback == "missing":
            library.unlink()
        with Terminal([host, *args, "--no-session"], project, env) as terminal:
            terminal.wait_for(b"interactive TUI", timeout=45)
            assert b":app=rpi-tui" not in terminal.output
            terminal.send(b"/quit\r")
            terminal.finish(0)
            terminal.assert_restored()
    backup.rename(library)
    installed_release.uninstall(root, host, project, env)
    assert not library.exists()
    with Terminal([host, "--no-session"], project, env) as terminal:
        terminal.wait_for(b"interactive TUI", timeout=45)
        terminal.send(b"/quit\r")
        terminal.finish(0)
    print("PASS prebuilt install, default startup, exact restore, corrupt index fallback and uninstall", flush=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--host", required=True, type=Path)
    parser.add_argument("--tui", required=True, type=Path)
    parser.add_argument("--extension", required=True, type=Path)
    parser.add_argument("--ask-user", required=True, type=Path)
    parser.add_argument("--server-extension", type=Path)
    parser.add_argument("--ui-extension", type=Path, help="exercise the native SDK UI fixture")
    parser.add_argument("--cwd-extension", type=Path, help="exercise the workspace handoff fixture")
    parser.add_argument("--installer-tests", type=Path, help="native rpi-cli lib test executable for the local release fixture")
    parser.add_argument("--installed-default-only", action="store_true", help="verify the installed default and native fallback")
    parser.add_argument("--session-switch", action="store_true", help="exercise saved session switching and cloning")
    parser.add_argument("--queue", action="store_true", help="exercise live steering and follow-ups")
    parser.add_argument("--tree-reload", action="store_true", help="exercise native tree and live reload RPC")
    parser.add_argument("--macos-host-area", action="store_true", help="exercise the detached macOS Host")
    args = parser.parse_args()
    if args.macos_host_area and sys.platform != "darwin":
        parser.error("--macos-host-area requires macOS")
    host, tui, extension, ask_user = (value.resolve() for value in
                                     (args.host, args.tui, args.extension, args.ask_user))
    version = subprocess.check_output([host, "--version"], text=True).split()[-1]
    # Darwin's socket path budget also includes the canonical temporary directory.
    prefix = "rpi-" if args.macos_host_area or args.installed_default_only else "rpi-tui-rpc-"
    with tempfile.TemporaryDirectory(prefix=prefix) as directory:
        root = Path(directory).resolve()
        with ThreadingHTTPServer(("127.0.0.1", 0), Model) as server:
            server.daemon_threads = True
            server.finish_response = threading.Event()
            server.ask_now = threading.Event()
            server.prompt_started = threading.Event()
            server.prompts = []
            server.answers = []
            server.tree_requests = []
            server.compaction_requests = []
            server.queue_prompts = []
            server.queue_started = threading.Event()
            server.queue_release = threading.Event()
            server.prompt_reply_release = threading.Event()
            server.prompt_reply_release.set()
            worker = threading.Thread(target=server.serve_forever, daemon=True)
            worker.start()
            try:
                if args.installed_default_only:
                    if args.installer_tests is None:
                        parser.error("--installed-default-only requires --installer-tests")
                    verify_installed_default(host, tui, extension, root, server, version,
                                             args.installer_tests.resolve(), args.cwd_extension)
                    return
                server.finish_response.set()
                verify_startup_updates(host, tui, extension, root / "updates", server, version)
                server.finish_response.clear()
                server.prompts.clear()
                server.tree_requests.clear()
                print("PASS startup updates for host and packages in fullscreen and regular modes", flush=True)
                verify_regular_exit(host, tui, extension, root / "exit", server.server_port, version)
                print("PASS regular Ctrl+C restores the shell below all footer modes", flush=True)
                env = configure(root, server.server_port, version)
                extensions = root / "agent" / "extensions"
                extensions.mkdir()
                shutil.copyfile(ask_user, extensions / ask_user.name)
                # The RPC child discovers the frontend extension normally. It
                # must stay passive because the child did not receive --tui.
                shutil.copyfile(extension, extensions / extension.name)
                project = root / "project"
                (project / ".rpi" / "extensions").mkdir(parents=True)
                with Terminal([tui, "--rpi", host], project, env) as terminal:
                    verify_transcript(terminal, server)
                    command_at = len(terminal.output)
                    terminal.send(b'/ask_user {"question":"Command fixture","options":["First choice","Second choice"]}\r')
                    terminal.wait_for("Enter select · Esc/Ctrl+C cancel".encode(), offset=command_at, timeout=30)
                    terminal.wait_screen("Second choice")
                    terminal.send(b"\x1b[B\r")
                    terminal.wait_screen("Selected: Second choice")
                    terminal.quit()
                    assert ALT_ENTER in terminal.output and ALT_EXIT in terminal.output
                print("PASS standalone RPC input, resize, live answer, streaming and cleanup", flush=True)

                with Terminal([tui, "--rpi", host, "--resume", "--tui-mode", "regular"], project, env) as terminal:
                    terminal.wait_for(b"Resume session", timeout=60)
                    terminal.send(b"\r")
                    terminal.wait_for(TAIL.encode(), timeout=60)
                    terminal.quit()
                    assert ALT_ENTER not in terminal.output
                print("PASS saved session picker and native transcript reload in regular mode", flush=True)

                plugin = [host, "--local-only", "--extension", extension,
                          "--tui=resume", "--tui-screen=regular"]
                with Terminal(plugin, project, env) as terminal:
                    terminal.wait_for(b"Resume session", timeout=60)
                    terminal.send(b"\r")
                    terminal.wait_for(TAIL.encode(), timeout=60)
                    terminal.quit()
                    assert ALT_ENTER not in terminal.output
                print("PASS stock host plugin flags and shared saved-session index", flush=True)

                registry = root / "home/.rpi-tui/sessions.json"
                session_id = json.loads(registry.read_text())["sessions"][0]["sessionId"]
                with Terminal([tui, "--rpi", host, "--registry", root / "independent.json",
                               "--session-id", session_id], project, env) as terminal:
                    terminal.wait_for(TAIL.encode(), timeout=60)
                    terminal.quit()
                print("PASS restores a native transcript outside the current index", flush=True)

                with Terminal([tui, "--rpi", host], project, env) as first:
                    first.wait_for(b"(fixture) parity-model", timeout=60)
                    with Terminal([tui, "--rpi", host], project, env) as second:
                        second.wait_for(b"(fixture) parity-model", timeout=60)
                        second.quit()
                    first.quit()
                print("PASS concurrent windows use independent index writers", flush=True)

                with Terminal([host, "--local-only", "--extension", extension, "--tui",
                               "--model", "alternate-model", "--session-dir", root / "sessions"], project, env) as terminal:
                    terminal.wait_for(b"(fixture) alternate-model", timeout=60)
                    ids = [entry["sessionId"] for entry in json.loads(registry.read_text())["sessions"]]
                    assert any(path.name.endswith(f"_{id}.jsonl") for id in ids
                               for path in (root / "sessions").rglob("*.jsonl"))
                    terminal.quit()
                print("PASS forwards model and transcript directory through plugin startup", flush=True)

                verify_long_history(tui, root, env)
                print("PASS long transcript pages backwards through native cursors", flush=True)

                if args.server_extension:
                    verify_remote_server(host, tui, args.server_extension.resolve(), root, env, server,
                                         queue_drafts=args.queue)
                    print("PASS authenticated stock TCP RPC startup, commands and remote cleanup", flush=True)

                verify_signal_cleanup(host, tui, root, env, hangup=True)
                print("PASS terminal hangup exits without SIGHUP", flush=True)
                verify_signal_cleanup(host, tui, root, env)
                print("PASS SIGTERM restores the terminal and reaps the RPC child", flush=True)

                if sys.platform.startswith("linux"):
                    verify_linux_host_area(host, tui, root, env)
                    print("PASS Linux shared Host RPC attach and detach", flush=True)
                if args.session_switch:
                    verify_session_switch(host, tui, root, env, server)
                    verify_launch_and_scope(host,tui,root,env,server,extension)
                    print("PASS scoped startup, private credential, cross-project restore and ephemeral sessions",flush=True)
                    print("PASS native session switching, naming, cloning, import, export and sharing", flush=True)
                if args.queue:
                    verify_queue(host, tui, root, env, server)
                    print("PASS live steering and follow-up queue delivery", flush=True)
                    verify_rejected_draft(tui, root, env)
                    print("PASS rejected prompt preserves the complete draft for retry", flush=True)
                    verify_abort_reclaims_images(host, tui, root, env, server)
                    print("PASS abort restores separate queued text and image pairs", flush=True)
                    verify_abort_reclaims_images(host, tui, root, env, server, dequeue=True)
                    print("PASS dequeue restores drafts without cancelling the active run", flush=True)
                    for pending in ("new", "clear", "clone"):
                        verify_abort_reclaims_images(host, tui, root, env, server, pending_switch=pending)
                    print("PASS pending switches protect all recovered text and image pairs", flush=True)
                    verify_compaction(host, tui, root, env, server)
                    print("PASS manual compaction uses the native provider and custom guidance", flush=True)
                    verify_pending_resume(host, tui, root, env, server)
                    print("PASS resumes an interrupted native run after a real child crash", flush=True)
                if args.tree_reload:
                    verify_prompt_recall(host, tui, root, env, server)
                    print("PASS prompt recall, native aliases, and model shortcuts", flush=True)
                    verify_configured_keys(host, tui, root, env)
                    print("PASS native settings keybindings and editor actions", flush=True)
                    verify_job_control(host, tui, root, env)
                    print("PASS Unix job suspension, foreground resume and terminal restoration", flush=True)
                    verify_user_shell(host, tui, root, env, server)
                    print("PASS native shell, persisted terminal display, copy and model context", flush=True)
                    verify_editor_and_provider_management(host, tui, root, env, server)
                    print("PASS external editor terminal handoff and masked provider management", flush=True)
                    verify_loaded_resources(host, tui, root, env, server, version)
                    print("PASS loaded skill and quoted template invocation through native prompts", flush=True)
                    verify_control_options(host, tui, root, env, server)
                    verify_tool_picker_preserves_last_tool(host, tui, root, env, server)
                    print("PASS native model, provider, thinking and tool selectors", flush=True)
                    verify_tree_reload(host, tui, root, env, server)
                    print("PASS native tree, live reload, usage, context files and terminal copy", flush=True)
                if args.ui_extension:
                    verify_extension_ui(host, tui, args.ui_extension.resolve(), root, env, server)
                    print("PASS attached extension status, notification, editor draft, auto-send and input dialogs", flush=True)
                if args.macos_host_area:
                    verify_macos_host_area(host, tui, root, env, server, tree=args.tree_reload)
                    print("PASS macOS named Host profile, model switch, question, detach and cleanup", flush=True)
            finally:
                server.queue_release.set()
                server.finish_response.set()
                server.ask_now.set()
                server.shutdown()
                worker.join()


if __name__ == "__main__":
    main()
