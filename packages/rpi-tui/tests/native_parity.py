"""Compare terminal cells and cursor placement with the built-in TUI."""

import argparse
import base64
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time
import threading
from http.server import ThreadingHTTPServer

from pty_rpc import ALT_ENTER, ALT_EXIT, Model, TAIL, Terminal, configure
from tui_screen import screen


class ToolModel(Model):
    """Exercise real native tools against a throwaway project on loopback."""

    calls = [
        ("read", {"path": "demo.md"}),
        ("edit", {"path": "demo.md", "oldText": "violet value", "newText": "green value"}),
        ("bash", {"command": "printf 'one\\ntwo\\nthree\\n'"}),
    ]

    def do_POST(self):
        payload = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        count = sum(message["role"] == "tool" for message in payload["messages"])
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        if count < len(self.calls):
            name, args = self.calls[count]
            if not count:
                self.delta({"content": "I'll check **demo.md**."})
            function = {"name": name, "arguments": json.dumps(args)}
            self.delta({"tool_calls": [{"index": 0, "type": "function",
                                        "id": f"tool-fixture-{count}", "function": function}]})
            reason = "tool_calls"
        else:
            self.delta({"content": "### Summary\n\nUpdated `demo.md`.\n\n- read a file\n"
                                   "- changed **one** line\n- ran a short command\n\nFinished tool example."})
            reason = "stop"
        self.send_frame({"choices": [{"index": 0, "delta": {}, "finish_reason": reason}],
                         "usage": {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}})
        self.wfile.write(b"data: [DONE]\n\n")

    def delta(self, delta):
        self.send_frame({"choices": [{"index": 0, "delta": delta, "finish_reason": None}]})


class TaskModel(ToolModel):
    calls = [
        ("todo", {"action": "add", "text": "Check all panels"}),
        ("todo", {"action": "update", "id": 0, "status": "in_progress"}),
        ("plan_mode_start", {}),
        ("plan_mode_complete", {"plan": "## Terminal checklist\n\n1. Verify width\n2. Verify focus"}),
        ("todo", {"action": "update", "id": 0, "status": "completed"}),
        ("todo", {"action": "add", "text": "Reopen this session"}),
    ]


def normalized_time(line):
    # PTYs don't share a clock. Keep status glyphs, titles, units, widths,
    # alignment, styles and cursor, ignoring only animation phase and digits.
    line = re.sub(r"^─ [⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏] Working… \d(?=s )", "─ ⠋ Working… 0", line)
    line = re.sub(r"^  ● \d\.\ds$", "  ● 0.0s", line)
    return re.sub(r"^(  ✓ ASK USER )\d\.\d(?=s [▸▾])", r"\g<1>0.0", line)


def capture_frame(terminal, name, keys, marker, *, live=False):
    size = terminal.size
    if keys:
        terminal.send(keys)
    deadline = time.monotonic() + 10
    previous = None
    while True:
        terminal.receive(.08)
        lines, cursor = screen(terminal.output, *size)
        if live:
            lines = [normalized_time(line) for line in lines]
        if name == "editor":
            ready = lines[-4] == "" and lines[-5] == marker and "Select model" not in lines
        else:
            ready = any(marker in line for line in lines)
        if name == "reply":
            # The host publishes the completed reply before swapping the
            # page. Wait for the temporary /usage and /tree notices to retire.
            ready = (ready and "↑10 ↓5" in lines[-1] and "Working" not in lines[-5]
                     and not any("cache hit ratio" in line or "no entries to navigate" in line
                                 for line in lines))
        if name.endswith((" startup turns", " manual", " fork reply", " tasks")):
            ready = ready and not any("Working…" in row for row in lines)
        if name == "durable continued page":
            ready = sum("Scanned raw records:" in line for line in lines) == 2
        if name in ("--mini export", "--mini import"):
            # Each rejected command prints the same error. Do not capture a
            # partially typed draft just because the previous notice matches.
            count = 3 if name == "--mini export" else 2
            ready = sum(marker in line for line in lines) == count
        if name == "--no-session saved manual":
            # A completed reply can paint before the host retires the previous
            # page and its switch/skill notices.
            ready = ready and not any("Switched to session" in line or
                                      "Skills available" in line for line in lines)
        if name == "regular recall":
            ready = ready and sum("tree fixture second" in line for line in lines) >= 3
        if name == "resume clear filter":
            ready = ready and "  Filter:" in lines
        if name == "unregistered command":
            ready = (ready and "↑10 ↓5" in lines[-1]
                     and not any("Working…" in line or "Unknown theme" in line for line in lines))
        if name == "settled question":
            ready = ready and "↑20 ↓10" in lines[-1] and any('✓ ask_user "' in line for line in lines)
        if name in ("settled question", "draft sent", "queue complete"):
            ready = ready and not any("Working…" in line for line in lines)
        complete = terminal.output.rfind(b"\x1b[?2026l") > terminal.output.rfind(b"\x1b[?2026h")
        if ready and previous == (lines, cursor) and complete:
            break
        previous = (lines, cursor)
        assert time.monotonic() < deadline, (name, marker, lines)
    visible = terminal.output.rfind(b"\x1b[?25h") >= terminal.output.rfind(b"\x1b[?25l")
    # A list with no focused text input has no caret. The hidden terminal
    # pen merely follows the last output byte, even when a checkbox toggles.
    # Keep checking the focus arrow, checkbox, SGR and hardware visibility.
    choosing = live and any("Enter select · Esc cancel" in line or
                            "Space toggle · Enter submit" in line for line in lines)
    startup_list = any("Tab: all projects · Enter to resume" in line for line in lines)
    protocol_list = ("Add provider · step 2/6" in lines and
                     "Enter selects · Esc cancels" in lines)
    settings = any("Default thinking" in line or "Terminal progress" in line for line in lines)
    waiting = "Provider authentication" in lines and "Please wait…" in lines
    if not visible and (cursor[1] == size[1] or choosing or startup_list or protocol_list or settings or waiting):
        cursor = None
    return lines, (visible, cursor), screen(terminal.output, *size, styles=True)


def capture(command, root, env, size):
    frames = {}
    with Terminal(command, root / "project", env) as terminal:
        terminal.resize(*size)
        for name, keys, marker in [
            ("welcome", b"", "parity-model"),
            ("completion", b"/m", "Choose a model"),
            ("models", b"odel\r", "Select model"),
            ("filter", b"alternate", "> alternate"),
            ("editor", b"\x1b", "─" * size[1]),
            ("settings", b"/settings\r", "Cycle scope"),
            ("thinking", b"\x03/think\r", "No reasoning"),
            ("themes", b"\x03/theme\r", "Monochrome"),
            ("images", b"\x03/images\r", "Placeholder only"),
            ("tools", b"\x03/tools\r", "[x] read"),
            ("scope", b"\x03/scoped-models\r", "Enter toggles"),
            ("usage", b"\x03/usage\r", "cache hit ratio"),
            ("tree", b"/tree\r", "session has no entries"),
            ("context", b"\x03/context\r", "Prompt templates:"),
            ("draft", b"\x03tree fixture hello", "tree fixture hello"),
            ("reply", b"\r", "Native branch response tree fixture"),
        ]:
            frames[name] = capture_frame(terminal, name, keys, marker)
        terminal.quit()
    return frames


def compare(host, frontend, size, port):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        native = capture([host, "--native-tui", "--tui-mode", "fullscreen"], root, env, size)
        extension = capture(frontend, root, env, size)
        # Only older installed builds use the standalone 12-row gear and a
        # removal warning. On those, compare shared blocks and the active dock.
        legacy = any("built-in TUI no longer" in line for line in native["welcome"][0])
        for name, depth in dict(welcome=5, completion=10, models=10, filter=9,
                                editor=5, settings=13, thinking=5, themes=5, images=5, tools=8, scope=10,
                                usage=5, tree=5, context=13, draft=5, reply=5).items():
            expected, cursor, native_styles = native[name]
            actual, position, extension_styles = extension[name]
            if not legacy:
                depth = size[0]
            elif name == "welcome":
                first = next(i for i, line in enumerate(expected) if "interactive TUI ·" in line)
                assert expected[first:first+5] == actual[8:13], (expected[:17], actual[:13])
                assert native_styles[first:first+5] == extension_styles[8:13]
            # Terminal history is top-aligned until the viewport fills. The
            # legacy deprecation warning shifts notices but not their contents.
            blocks = {
                "usage": (" Usage", 13),
                "tree": ("no entries to navigate", 1),
                "reply": (" tree fixture hello", 5),
            }
            if legacy and name in blocks:
                marker, length = blocks[name]
                ref = next(i for i, line in enumerate(expected) if marker in line)
                got = next(i for i, line in enumerate(actual) if marker in line)
                assert expected[ref:ref+length] == actual[got:got+length], name
                assert native_styles[ref:ref+length] == extension_styles[got:got+length], name
            assert actual[-depth:] == expected[-depth:], (name, expected[-depth:], actual[-depth:])
            assert position[0] == cursor[0], (name, cursor, position)
            if cursor[0]:
                assert position == cursor, (name, cursor, position)
            rows = list(range(size[0] - depth, size[0]))
            differences = [(row, col, native_styles[row][col], extension_styles[row][col])
                           for row in rows for col in range(size[1])
                           if native_styles[row][col] != extension_styles[row][col]]
            assert not differences, (name, "style", differences[:4])
            print("PASS", size, name)


def seeded_session(host, root, env):
    """Create forks with the native UI, including durable progress companions."""
    shared = root / "seed"
    command = [host, "--native-tui", "--tui-mode", "fullscreen", "--session-dir", shared]
    with Terminal(command, root / "project", env) as terminal:
        terminal.wait_for(b"(fixture) parity-model")
        for i in range(8):
            offset = len(terminal.output)
            text = f"tree fixture probe {i}"
            capture_frame(terminal, text, b"\x1b[200~" + text.encode() + b"\x1b[201~\r",
                          f"Native branch response {text}")
            terminal.wait_for(b"\x1b]7501;state=done:", offset=offset, visible=False)
        capture_frame(terminal, "open tree", b"/tree\r", "(current)")
        capture_frame(terminal, "navigate", b"probe 2\r", "Moved to the selected session entry")
        offset = len(terminal.output)
        capture_frame(terminal, "branch", b"tree fixture branch fork\r",
                      "Native branch response tree fixture branch fork")
        terminal.wait_for(b"\x1b]7501;state=done:", offset=offset, visible=False)
        terminal.quit()
    [path] = [p for p in shared.rglob("*_*.jsonl") if not p.name.endswith(".progress.jsonl")]
    return shared, path.relative_to(shared)


def check_frame(reference, label, terminal, name, keys, marker, *, live=False, leaf=None):
    lines, cursor, styles = capture_frame(terminal, name, keys, marker, live=live)
    if name == "new after reply":
        lines = [re.sub(r"(Started new session )[0-9a-f-]{36}\.", r"\g<1>" + "0" * 36 + ".", line)
                 for line in lines]
    if name.startswith("durable "):
        # Separate RPC children issue independent binding and journal UUIDs.
        # Keep the format, width, ordering and repeated references identical.
        ids = {}
        def normalize(match):
            return ids.setdefault(match[0], f"{len(ids):036d}")
        lines = [re.sub(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}",
                        normalize, line) for line in lines]
    if leaf is not None:
        # Independent journals assign different entry UUIDs. Check the real
        # value first, then compare its width, location and styles.
        assert len(leaf) == 36 and any(line.endswith(leaf) for line in lines), (leaf, lines)
        lines = [line.replace(leaf, "0" * len(leaf)) for line in lines]
    if label == "native":
        reference[name] = lines, cursor, styles
        return
    expected, position, colors = reference[name]
    delta = [(row, left, right) for row, (left, right) in enumerate(zip(expected, lines))
             if left != right]
    assert not delta, (name, delta[:5])
    assert position == cursor, (name, position, cursor)
    diff = [(i, j, old, new) for i, row in enumerate(colors)
            for j, (old, new) in enumerate(zip(row, styles[i])) if old != new]
    assert not diff, (name, "style", diff[:5])
    print("PASS", terminal.size, name)


def compare_regular(host, frontend, port):
    # The regular renderer leaves the prompt immediately below the transcript.
    # Keep these interactions within one viewport so every changed row can be
    # replayed without assuming a particular terminal scrollback policy.
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        reference = {}
        regular = [*frontend[:-1], "regular" if frontend[-1] == "fullscreen" else "--tui-screen=regular"]
        for label, command in [
                ("native", [host, "--native-tui", "--tui-mode", "regular"]),
                ("extension", regular)]:
            with Terminal([*command, "--session-dir", root / label], root / "project", env) as terminal:
                terminal.resize(50, 100)
                for name, keys, marker in [
                        ("regular header", b"", "parity-model"),
                        ("regular completion", b"/m", "Choose a model"),
                        ("regular models", b"odel\r", "Select model"),
                        ("regular filter", b"alternate", "> alternate"),
                        ("regular settings", b"\x03/settings\r", "Cycle scope"),
                        ("regular theme", b"\x03/theme\r", "Monochrome"),
                        ("regular draft", b"\x03tree fixture hello", "tree fixture hello"),
                        ("regular reply", b"\r", "↑10 ↓5"),
                        ("regular context", b"/context\r", "Prompt templates:"),
                        ("regular usage", b"\x03/usage\r", "cache hit ratio"),
                        ("regular follow-up", b"tree fixture second\r", "↑20 ↓10"),
                        ("regular recall", b"\x1b[A", "tree fixture second")]:
                    if name in ("regular reply", "regular follow-up"):
                        offset = len(terminal.output)
                        terminal.send(keys)
                        terminal.wait_for(b"\x1b]7501;state=done:", offset=offset, visible=False)
                        keys = b""
                    leaf = None
                    if name == "regular usage":
                        [journal] = [p for p in (root / label).rglob("*_*.jsonl")
                                     if not p.name.endswith(".progress.jsonl")]
                        entries = map(json.loads, reversed(journal.read_text().splitlines()))
                        leaf = next(row["id"] for row in entries if row.get("type") == "message")
                    check_frame(reference, label, terminal, name, keys, marker, leaf=leaf)
                terminal.send(b"\x03")
                terminal.quit()
                assert ALT_ENTER not in terminal.output and ALT_EXIT not in terminal.output


def compare_questions(command, label, root, env, server, reference):
    server.ask_now.set()
    server.finish_response.set()
    with Terminal([*command, "--session-dir", root / (label + "-questions")],
                  root / "project", env) as terminal:
        terminal.resize(42, 116)
        terminal.wait_screen("(fixture) parity-model")

        def check(name, keys, marker, title=None):
            offset = len(terminal.output)
            check_frame(reference, label, terminal, name, keys, marker, live=True)
            if title:
                signal = b":kind=question:msg=" + base64.b64encode(title.encode())
                terminal.wait_for(signal, offset=offset, visible=False)

        def settle(name, glyph, answer):
            offset = len(terminal.output)
            terminal.send(b"\r")
            terminal.wait_for(b"\x1b]7501;state=done:", offset=offset, visible=False)
            assert answer in server.answers[-1], server.answers[-1]
            check(name + " history", None, glyph + " ▸")
            check(name + " details", b"\x0f", glyph + " ▾")
            check(name + " close", b"\x0f", glyph + " ▸")

        check("batch question", b"batch dialog fixture\r", "→ [ ] First item", "Select fixture items")
        check("multiple choices", b" \x1b[B\x1b[B ", "→ [x] Third item")
        check("free response", b"\r", "Type a fixture response", "Type a fixture response")
        check("free text", b"typed fixture response", "> typed fixture response")
        settle("multiple", '"suggest":"Suggested value"}]', "typed fixture response")
        assert all(choice in server.answers[-1] for choice in ("First item", "Third item"))
        check("confirm", b"confirm dialog fixture\r", "→ Yes", "Confirm fixture action")
        check("decline", b"\x1b[B", "→ No")
        settle("confirm", 'ask_user "confirm"', "Declined: Confirm fixture action")
        terminal.quit()


def compare_streaming(host, frontend, server, ask_user):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, server.server_port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        extensions = root / "agent/extensions"
        extensions.mkdir()
        shutil.copyfile(ask_user, extensions / ask_user.name)
        reference = {}
        for label, command in [
                ("native", [host, "--native-tui", "--tui-mode", "fullscreen"]),
                ("extension", frontend)]:
            server.finish_response.clear()
            server.ask_now = threading.Event()
            server.prompt_started = threading.Event()
            server.queue_started = threading.Event()
            server.queue_release = threading.Event()
            server.queue_prompts = []
            server.answers = []
            with Terminal([*command, "--session-dir", root / label], root / "project", env) as terminal:
                def check(name, keys, marker):
                    check_frame(reference, label, terminal, name, keys, marker, live=True)

                terminal.resize(42, 116)
                terminal.wait_screen("(fixture) parity-model")
                terminal.send(b"ask for an option\r")
                assert server.prompt_started.wait(10)
                check("running", None, "Working…")
                terminal.send(b"\x1b[200~draft-must-survive\x1b[201~")
                terminal.wait_screen("draft-must-survive")
                server.ask_now.set()
                check("question", None, "→ First fixture")
                check("question navigation", b"\x1b[B", "→ Second fixture")
                check("streaming", b"\r", "fixture streams")
                assert "Second fixture" in str(server.answers)
                server.finish_response.set()
                check("settled question", None, TAIL)
                check("question details", b"\x0f", "args: question=")
                check("question collapsed", b"\x0f", 'ask_user "Choose the parity option" ▸')
                check("draft sent", b"\r", "Native model received the preserved draft.")
                terminal.send(b"queue fixture initial\r")
                assert server.queue_started.wait(10)
                check("steering", b"queue fixture steering\r", "Steering: queue fixture steering")
                check("follow-up", b"queue fixture followup\x1b\r", "Follow-up: queue fixture followup")
                server.queue_release.set()
                check("queue complete", None, "Native answer for queue fixture followup")
                assert server.queue_prompts == ["queue fixture initial", "queue fixture steering",
                                                "queue fixture followup"]
                terminal.quit()
            compare_questions(command, label, root, env, server, reference)


def compare_tasks(host, frontend, port, plugins):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        extensions = root / "agent/extensions"
        extensions.mkdir(exist_ok=True)
        for plugin in plugins:
            shutil.copyfile(plugin, extensions / plugin.name)
        reference = {}
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        for label, command in [("native", native), ("extension", frontend)]:
            for restore in (False, True):
                argv = [*command, "--session-dir", root / label]
                if restore:
                    argv.append("--continue")
                with Terminal(argv, root / "project", env) as terminal:
                    terminal.resize(60, 116)
                    terminal.wait_screen("(fixture) parity-model")
                    if not restore:
                        terminal.send(b"task example\r")
                    terminal.wait_screen("Finished tool example.")
                    prefix = "reopened" if restore else "settled"
                    check_frame(reference, label, terminal, f"{prefix} tasks", b"", "Plan · Ready")
                    check_frame(reference, label, terminal, f"{prefix} expand", b"\x0f", "Terminal checklist")
                    check_frame(reference, label, terminal, f"{prefix} collapse", b"\x0f", "Ctrl+O or /plan show")
                    check_frame(reference, label, terminal, f"{prefix} show", b"/plan show\r", "Plan · Ready")
                    check_frame(reference, label, terminal, f"{prefix} status", b"/plan status\r", "Ctrl+O or /plan show")
                    terminal.quit()


def compare_tools(host, frontend, port):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        path = root / "project/demo.md"
        reference = {}
        for label, command in [
                ("native", [host, "--native-tui", "--tui-mode", "fullscreen"]),
                ("extension", frontend)]:
            path.write_text("# Test note\n\nviolet value\nlast line\n")
            command = [*command, "--session-dir", root / label]
            for restore in (False, True):
                argv = [*command, "--continue"] if restore else command
                with Terminal(argv, root / "project", env) as terminal:
                    terminal.resize(55, 116)
                    terminal.wait_for(b"(fixture) parity-model")
                    if not restore:
                        terminal.send(b"tool example\r")
                    terminal.wait_screen("Finished tool example.")
                    assert "green value" in path.read_text()
                    prefix = "restored" if restore else "settled"
                    glyph = "▾" if restore else "▸"
                    check_frame(reference, label, terminal, f"{prefix} cards", b"", f"✓ read demo.md {glyph}")
                    glyph = "▸" if restore else "▾"
                    check_frame(reference, label, terminal, f"{prefix} toggle", b"\x0f", f"✓ read demo.md {glyph}")
                    if restore:
                        check_frame(reference, label, terminal, "shell command",
                                    b"!printf hello\r", 'bashExecution: {"command":"printf hello"')
                        check_frame(reference, label, terminal, "excluded shell command",
                                    b"!!printf private\r", 'bashExecution: {"command":"printf private"')
                    terminal.quit()


def compare_startup(host, frontend, port):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        seed, _ = seeded_session(host, root, env)
        reference = {}
        if "--tui" in frontend:
            frontend = ["--tui=resume" if arg == "--tui" else arg for arg in frontend]
        else:
            frontend = [*frontend, "--resume"]
        for label, command in [
                ("native", [host, "--native-tui", "--tui-mode", "fullscreen", "--resume"]),
                ("extension", frontend)]:
            sessions = root / label
            shutil.copytree(seed, sessions)
            with Terminal([*command, "--session-dir", sessions], root / "project", env) as terminal:
                for name, keys, marker in [
                    ("resume startup", b"", "tree fixture probe 0"),
                    ("resume filter", b"probe", "Filter: probe"),
                    ("resume all", b"\t", "project · "),
                    ("resume clear filter", b"\x1b", "tree fixture probe 0"),
                    ("resume selected", b"\r", "Native branch response tree fixture branch fork"),
                ]:
                    check_frame(reference, label, terminal, name, keys, marker)
                terminal.quit()


def compare_history(host, frontend, port):
    """Real native journal spanning three 50-entry windows, including progress."""
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        seed = root / "seed"
        with Terminal([*native, "--session-dir", seed], root / "project", env) as terminal:
            terminal.wait_screen("(fixture) parity-model")
            for i in range(54):
                offset = len(terminal.output)
                terminal.send(f"tree fixture page {i:02d}\r".encode())
                terminal.wait_for(b"\x1b]7501;state=done:", offset=offset, visible=False)
            terminal.quit()
        [journal] = [p.relative_to(seed) for p in seed.rglob("*_*.jsonl")
                     if not p.name.endswith(".progress.jsonl")]
        reference = {}
        for label, command in [("native", native), ("extension", frontend)]:
            session_dir = root / label
            shutil.copytree(seed, session_dir)
            argv = [*command, "--session-dir", session_dir, "--session", session_dir / journal]
            with Terminal(argv, root / "project", env) as terminal:
                terminal.resize(96, 390)
                terminal.wait_screen("Native branch response tree fixture page 53")
                check_frame(reference, label, terminal, "durable run list", b"/durable runs\r",
                            "Displayed 54 of 54 verified run rows")
                check_frame(reference, label, terminal, "durable first page", b"/durable runs-page\r",
                            "Next page command:")
                rows = screen(terminal.output, *terminal.size)[0]
                more = next(row.split("Next page command: ")[1] for row in rows if "Next page command:" in row)
                assert more.startswith("/durable runs-page {") and more.endswith("}")
                latest = next(re.search(r'Run "([^"]+)"', row)[1]
                              for row in rows if 'Run "' in row and " | status " in row)
                check_frame(reference, label, terminal, "durable continued page",
                            b"\x1b[200~" + more.encode() + b"\x1b[201~\r", "Scanned raw records:")
                request = json.dumps({"action": "status", "runId": latest})
                check_frame(reference, label, terminal, "durable explicit run",
                            f"/durable {request}\r".encode(), f'Explicit run "{latest}"')
                terminal.quit()
            with Terminal(argv, root / "project", env) as terminal:
                for name, keys, marker in [
                    ("latest", b"", "Native branch response tree fixture page 53"),
                    ("back one", b"/history older\r", "Native branch response tree fixture page 28"),
                    ("back two", b"/history\r", "Native branch response tree fixture page 03"),
                    ("forward one", b"/history newer\r", "tree fixture page 04"),
                    ("jump latest", b"/history latest\r", "Native branch response tree fixture page 53"),
                    ("page up", b"\x1b[5~", "Jump to latest message"),
                    ("end", b"\x1b[F", "Native branch response tree fixture page 53"),
                    ("home", b"\x1b[H", "tree fixture page 29"),
                    ("page up at start", b"\x1b[5~", "Native branch response tree fixture page 28"),
                    ("page down at end", b"\x1b[6~", "tree fixture page 29"),
                    ("previous again", b"/history older\r", "Native branch response tree fixture page 28"),
                    ("end across pages", b"\x1b[F", "Native branch response tree fixture page 53"),
                    ("before live reply", b"/history older\r", "Native branch response tree fixture page 28"),
                    ("pinned during reply", b"tree fixture live reply\r", "↑550 ↓275"),
                    ("latest live reply", b"/history latest\r", "Native branch response tree fixture live reply"),
                    ("updated boundary", b"/history older\r", "Native branch response tree fixture page 29"),
                ]:
                    if name == "pinned during reply":
                        offset = len(terminal.output)
                        terminal.send(keys)
                        terminal.wait_for(b"\x1b]7501;state=done:", offset=offset, visible=False)
                        keys = b""
                    check_frame(reference, label, terminal, name, keys, marker)
                terminal.quit()


def compare_notices(host, frontend, port):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        project = root / "project"
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        settings = root / "agent/settings.json"
        prefs = json.loads(settings.read_text())
        seed, journal = seeded_session(host, root, env)
        reference = {}
        for label, command in [
                ("native", [host, "--native-tui", "--tui-mode", "fullscreen"]),
                ("extension", frontend)]:
            sessions = root / label
            shutil.copytree(seed, sessions)
            argv = [*command, "--session-dir", sessions]
            prefs["lastRpiChangelogVersion"] = "1.1.0"
            prefs["collapseChangelog"] = False
            settings.write_text(json.dumps(prefs))
            with Terminal([*argv, "--session", sessions / journal], project, env) as terminal:
                check_frame(reference, label, terminal, "defer update", b"",
                            "Native branch response tree fixture branch fork")
                terminal.quit()
            assert json.loads(settings.read_text())["lastRpiChangelogVersion"] == "1.1.0"
            with Terminal(argv, project, env) as terminal:
                terminal.resize(64, 116)
                check_frame(reference, label, terminal, "expanded update", b"", "What's New")
                terminal.quit()
            assert json.loads(settings.read_text())["lastRpiChangelogVersion"] == version
            prefs["collapseChangelog"] = True
            settings.write_text(json.dumps(prefs))
            with Terminal(argv, project, env) as terminal:
                check_frame(reference, label, terminal, "collapsed update", b"", "Use /changelog")
                check_frame(reference, label, terminal, "empty export", b"/export\r", "/session.md")
                assert (project / "session.md").is_file()
                check_frame(reference, label, terminal, "invalid export", b"/export xml\r",
                            "Unknown export format: xml")
                check_frame(reference, label, terminal, "name export", b"/name Demo\r", "Session renamed")
                check_frame(reference, label, terminal, "html export", b"/export html\r", "/Demo.html")
                check_frame(reference, label, terminal, "jsonl export", b"/export jsonl\r", "/Demo.jsonl")
                check_frame(reference, label, terminal, "bad changelog", b"/changelog bad\r",
                            "Usage: /changelog [all]")
                check_frame(reference, label, terminal, "release notes", b"/changelog\r",
                            "Recent Changes")
                terminal.quit()
            for name in ("session.md", "Demo.html", "Demo.jsonl"):
                (project / name).unlink()


def compare_resources(host, frontend, server):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, server.server_port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        (root / "agent/AGENTS.md").write_text("These instructions are for an offline test.")
        skill = root / "agent/skills/context-check/SKILL.md"
        skill.parent.mkdir(parents=True)
        metadata = "---\nname: context-check\ndescription: Native fixture skill\n---\n"
        template = root / "agent/prompts/greet-fixture.md"
        template.parent.mkdir()
        template.write_text("---\ndescription: Greeting template fixture\n---\nFixture rendered $1 / $2\n")
        reference = {}
        for label, command in [
                ("native", [host, "--native-tui", "--tui-mode", "fullscreen"]),
                ("extension", frontend)]:
            server.resource_prompts = []
            skill.write_text(metadata + "Private skill marker SNAPSHOT\n")
            with Terminal([*command, "--session-dir", root / label], root / "project", env) as terminal:
                terminal.resize(45, 116)

                def check(name, keys, marker, *, live=False):
                    check_frame(reference, label, terminal, name, keys, marker, live=live)

                def start_resource(keys):
                    previous = len(server.resource_prompts)
                    server.prompt_reply_release.clear()
                    terminal.send(keys)
                    deadline = time.monotonic() + 10
                    while len(server.resource_prompts) == previous and time.monotonic() < deadline:
                        terminal.receive(.05)
                    assert len(server.resource_prompts) == previous + 1, keys

                def finish(name, keys, marker):
                    offset = len(terminal.output)
                    if keys:
                        terminal.send(keys)
                    server.prompt_reply_release.set()
                    terminal.wait_for(b"\x1b]7501;state=done:", offset=offset, visible=False)
                    check(name, None, marker)

                check("resource header", b"", "Skills (1)")
                check("loaded skills", b"/skills\r", "Invoke with:")
                check("resource list", b"/context\r", "Greeting template fixture")
                check("filter resources", b"fixture", "> fixture")
                check("dismiss context", b"\r", "Invoke with:")
                assert b"Private skill marker" not in terminal.output
                check("skill completion", b"/skill:context-", "/skill:context-check")
                check("template completion", b"\x15/greet-fix", "Greeting template fixture")
                finish("unknown skill syntax", b"\x15/skill:parity-missing  pass  through\r",
                       "Model received the unknown skill.")
                assert server.prompts[-1] == "/skill:parity-missing  pass  through", server.prompts[-1]
                check("unknown explicit skill", b"/skills parity-missing\r", 'Unknown skill "parity-missing"')
                skill.write_text(metadata + "Private skill marker LIVE\n")
                try:
                    start_resource(b"/skills context-check custom  instructions\r")
                    assert "SNAPSHOT" in server.resource_prompts[-1]
                    assert "custom instructions" in server.resource_prompts[-1]
                    check("activation", None, "Activating context-check", live=True)
                    check("busy skill", b"/skills context-check\r", "A run is already in progress", live=True)
                    finish("completed skill", None, "Native model received the resource fixture.")
                finally:
                    server.prompt_reply_release.set()
                try:
                    start_resource(b"/skill:context-check suffix\r")
                    check("live skill input", None, "/skill:context-check suffix", live=True)
                    finish("live skill", None, "Native model received the resource fixture.")
                finally:
                    server.prompt_reply_release.set()
                assert "Private skill marker LIVE" in server.resource_prompts[-1]
                finish("short template name", b'/greet-fixture "one two" three\r',
                       "Native model received the resource fixture.")
                assert server.resource_prompts[-1] == '/greet-fixture "one two" three', server.resource_prompts[-1]
                check("template after tab", b"/greet-fix\t", "/greet-fixture")
                assert screen(terminal.output, *terminal.size)[0][-4] == " /greet-fixture"
                finish("tab completed template", b' "one two" three\r',
                       "Native model received the resource fixture.")
                assert server.resource_prompts[-1] == '/greet-fixture "one two" three', server.resource_prompts[-1]
                finish("rendered template", b'/template:greet-fixture "one two" three\r',
                       "Native model received the resource fixture.")
                assert "Fixture rendered one two / three" in server.resource_prompts[-1]
                terminal.quit()


def compare_fork(host, frontend, port):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        seed, journal = seeded_session(host, root, env)
        original = (seed / journal).read_bytes()
        records = [json.loads(line) for line in original.splitlines()]
        source = records[0]["id"]
        ids = [row["id"] for row in records if row.get("type") == "message"]
        reference = {}
        for label, command in [("native", [host, "--native-tui", "--tui-mode", "fullscreen"]),
                               ("extension", frontend)]:
            # Select the third reply on the abandoned branch. A whole-branch
            # clone or an off-by-one error produces distinct persisted IDs.
            for mode, target, position, keep in [
                    ("default", ids[5], [], 5), ("inclusive", ids[5], ["--fork-position=AT"], 6),
                    ("exclusive", ids[4], ["--fork-position", "before"], 4),
                    ("empty", ids[0], [], 0)]:
                folder = root / f"{label}-{mode}"
                shutil.copytree(seed, folder)
                args = [*command, "--session-dir", folder, "--fork", source,
                        "--fork-entry", target, *position, "--name", "Destination only"]
                with Terminal(args, root / "project", env) as terminal:
                    terminal.resize(46, 116)
                    check_frame(reference, label, terminal, f"{mode} fork", b"", "(fixture) parity-model")
                    terminal.wait_screen("Destination only")
                    check_frame(reference, label, terminal, f"{mode} fork reply",
                                b"tree fixture new destination\r", "Native branch response tree fixture new destination")
                    terminal.quit()
                assert (folder / journal).read_bytes() == original
                [child] = [p for p in folder.rglob("*_*.jsonl")
                           if p != folder / journal and not p.name.endswith(".progress.jsonl")]
                rows = [json.loads(line) for line in child.read_bytes().splitlines()]
                copied = [row["id"] for row in rows if row.get("type") == "message"]
                assert copied[:-2] == ids[:keep], (mode, copied, ids[:keep])


def compare_initial(host, frontend, server):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, server.server_port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        project = root / "project"
        note = project / "startup note.txt"
        note.write_text("Private skill marker 文件\n")
        models_path = root / "agent/models.json"
        models = json.loads(models_path.read_text())
        models["providers"]["fixture"]["models"][0]["input"] = ["text", "image"]
        models_path.write_text(json.dumps(models))
        png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
        (project / "sample.bin").write_bytes(base64.b64decode(png))
        attached = f'<file name="{note}">\n{note.read_text()}\n</file>\nfirst turn'
        server.resource_prompts = []
        reference = {}
        for label, command in [("native", [host, "--native-tui", "--tui-mode", "fullscreen"]),
                               ("extension", frontend)]:
            for mode, args, expected in [
                    ("positional", ["tree fixture one", "tree fixture two"],
                     ["tree fixture one", "tree fixture two"]),
                    ("image", ["@sample.bin", "tree fixture image", "tree fixture plain"],
                     ["tree fixture image", "tree fixture plain"]),
                    ("file", ["first turn", "@" + note.name, "tree fixture after file"],
                     [attached, "tree fixture after file"])]:
                start = len(server.prompts)
                folder = root / f"{label}-{mode}"
                with Terminal([*command, "--session-dir", folder, "-n", "Session 一个",
                               "--timeout=90", "--stream-idle-timeout", "0", *args], project, env) as terminal:
                    terminal.resize(38, 116)
                    terminal.wait_screen("Session 一个")
                    check_frame(reference, label, terminal, f"{mode} startup turns", b"", "↑20 ↓10")
                    assert server.prompts[start:] == expected, server.prompts[start:]
                    if mode == "image":
                        first, second = server.tree_requests[-2:]
                        image_turn = [m for m in first if m["role"] == "user"][-1]
                        urls = [p["image_url"]["url"] for p in image_turn["content"] if p["type"] == "image_url"]
                        assert urls == ["data:image/png;base64," + png]
                        assert png not in str([m for m in second if m["role"] == "user"][-1])
                    check_frame(reference, label, terminal, f"{mode} draft", b"one more", "one more")
                    check_frame(reference, label, terminal, f"{mode} manual", b"\x15tree fixture manual\r",
                                "↑30 ↓15")
                    terminal.quit()
                    assert server.prompts[start:] == [*expected, "tree fixture manual"]
                with Terminal([*command, "--session-dir", folder, "--continue"], project, env) as terminal:
                    check_frame(reference, label, terminal, f"{mode} restored", b"",
                                "Native branch response tree fixture manual")
                    terminal.quit()
                    assert server.prompts[start:] == [*expected, "tree fixture manual"]
                if mode == "positional":
                    with Terminal([*command, "--session-dir", folder, "--continue", "--name="],
                                  project, env) as terminal:
                        terminal.resize(38, 116)
                        check_frame(reference, label, terminal, "clear restored name", b"",
                                    "Native branch response tree fixture manual")
                        assert "Session 一个" not in str(screen(terminal.output, *terminal.size)[0])
                        terminal.quit()


def compare_project(host, frontend, port):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        project = root / "project"
        config = project / ".rpi"
        for folder, color in [(root / "agent", "#1155aa"), (config, "#39cba4")]:
            (folder / "themes").mkdir(parents=True)
            data = {"name": "Ocean", "colors": {"accent": color, "muted": color}}
            (folder / "themes/Ocean.json").write_text(json.dumps(data))
        (config / "themes/Project.json").write_text(json.dumps({"name": "Project"}))
        prefs = root / "agent/settings.json"
        original = json.loads(prefs.read_text())
        overrides = {"editorPaddingX": 3, "autocompleteMaxVisible": 2,
                     "hideThinkingBlock": True, "quietStartup": True,
                     "terminal": {"showImages": False}, "showCacheMissNotices": True,
                     "theme": "Ocean"}
        (config / "settings.json").write_text(json.dumps(overrides))
        reference = {}
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        if "--extension" in frontend:
            native += ["--extension", frontend[frontend.index("--extension") + 1]]
        for label, command in [("native", native), ("extension", frontend)]:
            for case, trusted, args in [
                    ("untrusted", False, []), ("trusted", True, []),
                    ("denied", True, ["--no-approve"]),
                    ("approved verbose", False, ["--approve", "--verbose"])]:
                (root / "agent/trust.json").write_text(json.dumps({str(project): trusted}))
                argv = [*command, *args, "--session-dir", root / f"{label}-{case}"]
                with Terminal(argv, project, env) as terminal:
                    terminal.resize(38, 116)
                    for name, keys, marker in [
                            ("header", b"", "(fixture) parity-model"),
                            ("padding", b"hello", "hello"),
                            ("suggestions", b"\x15/", "→ /help Show available commands"),
                            ("themes", b"theme\r", "Monochrome"),
                            ("settings", b"\x03/settings\r", "Cycle scope")]:
                        check_frame(reference, label, terminal, f"{case} {name}", keys, marker)
                    terminal.send(b"\x03")
                    if case == "trusted":
                        # Reload re-evaluates trust. The selected name now
                        # resolves to the global file and its watch follows.
                        local = config / "themes/Ocean.json"
                        global_file = root / "agent/themes/Ocean.json"
                        old_local, old_global = local.read_bytes(), global_file.read_bytes()
                        check_frame(reference, label, terminal, "revoke trust", b"/trust no\r",
                                    "Current project marked untrusted.")
                        check_frame(reference, label, terminal, "reload trust", b"/reload\r", "Reloaded ")
                        check_frame(reference, label, terminal, "revoked themes", b"/theme\r",
                                    "Monochrome")
                        assert not any("Project " in line for line in screen(terminal.output, *terminal.size)[0])
                        terminal.send(b"\x03")
                        local.write_text("{")
                        global_file.write_text(json.dumps({"name": "Ocean", "colors": {"accent": "#ee7733"}}))
                        check_frame(reference, label, terminal, "retarget theme watch", b"",
                                    "Theme set to Ocean (saved)")
                        assert b"cannot load theme" not in terminal.output
                        local.write_bytes(old_local)
                        global_file.write_bytes(old_global)
                    terminal.quit()
                # A successful live file update persists the active spec.
                expected = dict(original, theme="Ocean") if case == "trusted" else original
                assert json.loads(prefs.read_text()) == expected, (label, case, json.loads(prefs.read_text()))
                prefs.write_text(json.dumps(original))
                assert json.loads((config / "settings.json").read_text()) == overrides


def compare_file_theme(host, frontend, port):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        prefs = root / "agent/settings.json"
        original = prefs.read_bytes()
        path = root / "agent/themes/Ocean.json"
        path.parent.mkdir()

        def write(color):
            data = {"name": "Ocean", "colors": {"accent": color, "muted": color}}
            pending = path.with_suffix(".tmp")
            pending.write_text(json.dumps(data))
            pending.replace(path)

        reference = {}
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        if "--extension" in frontend:
            native += ["--extension", frontend[frontend.index("--extension") + 1]]
        for label, command in [("native", native), ("extension", frontend)]:
            prefs.write_bytes(original)
            write("#1155aa")
            prefs.write_text(json.dumps(dict(json.loads(original), theme="monochrome")))
            for mode, args, marker in [
                    ("preset", ["--theme=light"], "Light background (current)"),
                    ("named", ["--theme", "Ocean"], "Custom theme (current)"),
                    ("file", ["--theme", path], "Ocean"),
                    ("disabled", ["--no-themes"], "Default dark theme (current)")]:
                with Terminal([*command, *args, "--session-dir", root / f"{label}-{mode}"],
                              root / "project", env) as terminal:
                    check_frame(reference, label, terminal, f"{mode} startup", b"", "(fixture) parity-model")
                    check_frame(reference, label, terminal, f"{mode} choice", b"/theme\r", marker)
                    if mode == "disabled":
                        assert "Ocean" not in str(screen(terminal.output, *terminal.size)[0])
                    terminal.send(b"\x03")
                    terminal.quit()
                    assert json.loads(prefs.read_text())["theme"] == "monochrome"
            prefs.write_bytes(original)
            with Terminal([*command, "--session-dir", root / label], root / "project", env) as terminal:
                terminal.resize(46, 116)
                terminal.wait_screen("(fixture) parity-model")

                def check(name, keys, marker):
                    check_frame(reference, label, terminal, name, keys, marker)

                def wait_for_save(count):
                    deadline = time.monotonic() + 6
                    while time.monotonic() < deadline:
                        terminal.receive(.08)
                        if sum(saved in row for row in screen(terminal.output, *terminal.size)[0]) == count:
                            return
                    raise AssertionError(f"expected {count} theme updates")

                saved = "Theme set to Ocean (saved)"
                check("custom theme list", b"/theme\r", "Ocean")
                check("custom theme", b"\x1b[A\r", saved)
                assert json.loads(prefs.read_text())["theme"] == "Ocean"
                check("current file theme", b"/theme\r", "Custom theme (current)")
                check("preserve theme draft", b"\x03draft in progress", "draft in progress")
                write("#39cba4")
                wait_for_save(2)
                check("replace theme file", None, "draft in progress")
                path.write_text("{")
                check("invalid theme change", None, "cannot load theme")
                write("#ae458c")
                wait_for_save(3)
                check("repair theme file", None, "draft in progress")
                check("stop watching", b"\x15/theme light\r", "Theme set to Light (saved)")
                path.write_text("{")
                deadline = time.monotonic() + 1.3
                while time.monotonic() < deadline:
                    terminal.receive(.1)
                check("inactive theme", b"/theme\r", "Light background (current)")
                write("#1155aa")
                terminal.send(b"\x03/theme Ocean\r")
                wait_for_save(4)
                check("file theme by name", None, saved)
                assert json.loads(prefs.read_text())["theme"] == str(path)
                path.unlink()
                check("theme deleted", None, "cannot read theme file")
                check("theme fallback", b"/reload\r", "Reloaded ")
                check("default restored", b"/theme\r", "Default dark theme (current)")
                terminal.send(b"\x03")
                terminal.quit()


def compare_settings(host, frontend, port):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        prefs = root / "agent/settings.json"
        original = prefs.read_bytes()
        reference = {}
        down = b"\x1b[B"
        for label, command in [
                ("native", [host, "--native-tui", "--tui-mode", "fullscreen"]),
                ("extension", frontend)]:
            prefs.write_bytes(original)
            argv = [*command, "--session-dir", root / label]
            with Terminal(argv, root / "project", env) as terminal:
                terminal.resize(48, 116)
                terminal.wait_screen("(fixture) parity-model")

                def check(name, keys, marker):
                    check_frame(reference, label, terminal, name, keys, marker)

                check("settings menu", b"/settings\r", "Cycle scope")
                check("hide thinking", down * 4 + b" ", "Thinking blocks hidden.")
                check("disable images", down + b"\r", "Inline images disabled.")
                check("restore images", b" ", "images will stay as text placeholders")
                check("cache notices", down + b" ", "Cache miss notices enabled.")
                check("quiet startup", down + b" ", "Disable the verbose startup")
                check("collapse notes", down + b" ", "Show a compact upgrade")
                check("terminal progress", down + b" ", "OSC 9;4")
                check("copy selection", down + b" ", "Copy on select disabled.")
                check("double escape", down + b" ", "empty editor")
                check("editor padding", down + b" ", "Horizontal editor padding")
                check("max suggestions", down + b" ", "Max autocomplete rows")
                check("disable HTTP timeout", down + b" ", "Idle gap allowed")
                for expected in ("30s", "1m", "5m"):
                    check("timeout " + expected, b" ", expected)
                check("close settings", b"\x03", "Copy on select disabled.")
                check("theme command", b"/theme light\r", "Theme set to Light (saved)")
                check("theme selector", b"/theme\r", "Monochrome")
                check("choose theme", down + b"\r", "Theme set to Monochrome (saved)")
                terminal.quit()
            settings = json.loads(prefs.read_text())
            for key, value in [("hideThinkingBlock", True), ("showImages", True),
                               ("showCacheMissNotices", True), ("quietStartup", True),
                               ("collapseChangelog", True), ("showTerminalProgress", False),
                               ("fullscreenCopyOnSelect", False), ("doubleEscapeAction", "fork"),
                               ("editorPaddingX", 2), ("autocompleteMaxVisible", 7),
                               ("httpIdleTimeout", 300000), ("theme", "monochrome")]:
                assert settings.get(key) == value, (key, settings.get(key))
            with Terminal(argv, root / "project", env) as terminal:
                terminal.resize(48, 116)
                check_frame(reference, label, terminal, "settings restart", b"", "(fixture) parity-model")
                check_frame(reference, label, terminal, "new editor spacing", b"hello", "hello")
                check_frame(reference, label, terminal, "more suggestions", b"\x15/", "/version Show version information")
                check_frame(reference, label, terminal, "reopen settings", b"settings\r", "Cycle scope")
                check_frame(reference, label, terminal, "saved timeout", b"\x1b[A", "Idle gap allowed")
                terminal.send(b"\x03")
                terminal.quit()


def compare_widgets(host, frontend, port, fixture):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        plugins = root / "agent/extensions"
        plugins.mkdir(exist_ok=True)
        shutil.copyfile(fixture, plugins / fixture.name)
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        reference = {}
        for label, command in [("native", native), ("extension", frontend)]:
            with Terminal([*command, "--session-dir", root / label], root / "project", env) as terminal:
                terminal.resize(38, 116)
                terminal.wait_screen("(fixture) parity-model")

                def check(name, marker):
                    keys = f"/rpc_ui_fixture {name}\r".encode()
                    check_frame(reference, label, terminal, f"widget {name}", keys, marker)

                check("panels", "Native passive panel contents")
                check("pet", "Native stage")
                check("pet-work", "Native work")
                check("pet-off", "Restored transcript")
                check("rails", "Right monitor")
                check("move", "Left monitor")
                check("clear", "Removed panels")
                check("side", "Enter ask")
                check_frame(reference, label, terminal, "side draft", b"separate", "separate")
                check_frame(reference, label, terminal, "main draft", b"\x1b[<0;18;35Mmain-only", "main-only")
                check_frame(reference, label, terminal, "side paste", b"\x1b[<0;92;35M\x1b[200~ paste\x1b[201~", "separate paste")
                check_frame(reference, label, terminal, "side hidden", b"\x1b", "Esc abort · /help")
                check_frame(reference, label, terminal, "side restored", b"\x15/rpc_ui_fixture side\r", "separate paste")
                check_frame(reference, label, terminal, "side reply",
                            b"\x15tree fixture independent side turn\r", "Independent side reply")
                terminal.resize(34, 90)
                check_frame(reference, label, terminal, "side narrow", b"", "Ctrl+C cancel")
                check_frame(reference, label, terminal, "side scroll", b"\x1b[5~\x1b[1;5F", "Independent side reply")
                check_frame(reference, label, terminal, "side close", b"\x1b", "Esc abort · /help")
                terminal.quit()

            with Terminal([*command, "--session-dir", root / label], root / "project", env) as terminal:
                terminal.resize(38, 116)
                terminal.wait_screen("(fixture) parity-model")
                steps = [
                    ("single line", b"/rpc_ui_fixture input\r", "Fixture input"),
                    ("input", b"single value", "single value"),
                    ("accepted", b"\r", "Fixture accepted single value"),
                    ("multiline", b"/rpc_ui_fixture editor\r", "prefilled editor fixture"),
                    ("edited", b"\r", "Fixture accepted prefilled editor fixture"),
                    ("selector", b"/rpc_ui_fixture select\r", "Select a fixture"),
                    ("object", b"\x1b[B", "→ Structured row"),
                    ("object value", b"\r", "Fixture selected item-2"),
                    ("again", b"/rpc_ui_fixture select\r", "Select a fixture"),
                    ("string value", b"\r", "Fixture selected Plain row"),
                    ("empty", b"/rpc_ui_fixture empty\r", "Extension selector has no items"),
                    ("reopen", b"/rpc_ui_fixture input\r", "Fixture input"),
                    ("cancel", b"\x1b", "Fixture cancelled"),
                    ("markdown", b"/rpc_ui_fixture markdown\r", "Fixture heading"),
                ]
                for name, keys, marker in steps:
                    check_frame(reference, label, terminal, f"command {name}", keys, marker)
                terminal.quit()

        regular = [*frontend[:-1], "regular" if frontend[-1] == "fullscreen" else "--tui-screen=regular"]
        for label, command in [("native", [*native[:-1], "regular"]), ("extension", regular)]:
            with Terminal([*command, "--session-dir", root / label], root / "project", env) as terminal:
                terminal.resize(38, 116)
                terminal.wait_screen("(fixture) parity-model")
                check_frame(reference, label, terminal, "regular side", b"/rpc_ui_fixture side\r", "Enter ask")
                check_frame(reference, label, terminal, "regular draft", b"side only", "side only")
                terminal.send(b"\x1b")
                terminal.wait_screen("Esc abort · /help")
                terminal.quit()


def compare_clipboard(host, frontend, server):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, server.server_port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        project = root / "project"
        models = root / "agent/models.json"
        catalog = json.loads(models.read_text())
        catalog["providers"]["fixture"]["models"][0]["input"] = ["text", "image"]
        models.write_text(json.dumps(catalog))
        png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
        for path in ("file one.png", "file two.png"):
            (project / path).write_bytes(base64.b64decode(png))
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        reference = {}
        for label, command in [("native", native), ("extension", frontend)]:
            for limit in ("0", "12"):
                # OSC output goes only to our isolated PTY, never the desktop.
                settings = dict(env, PI_CLIPBOARD_OSC52="1", RPI_OSC52_MAX_ENCODED_LENGTH=limit)
                with Terminal([*command, "--no-session"], project, settings) as terminal:
                    terminal.resize(38, 116)
                    terminal.wait_screen("(fixture) parity-model")
                    if limit == "0":
                        keys = b'\x1b[200~"./file one.png" ./file\\ two.png\x1b[201~'
                        check_frame(reference, label, terminal, "attachment stage", keys, "Dropped images attached to the next prompt.")
                    terminal.send(b"tree fixture clipboard\r")
                    answer = "Native branch response tree fixture clipboard"
                    terminal.wait_screen(answer)
                    terminal.wait_screen("↑10 ↓5")
                    if limit == "0":
                        user = [m for m in server.tree_requests[-1] if m["role"] == "user"][-1]
                        urls = [p["image_url"]["url"] for p in user["content"] if p["type"] == "image_url"]
                        assert urls == ["data:image/png;base64," + png] * 2
                    before = len(terminal.output)
                    marker = "Copied last reply" if limit == "0" else "Clipboard unavailable"
                    check_frame(reference, label, terminal, f"clipboard {limit}", b"/copy\r", marker)
                    output = terminal.output[before:]
                    if limit == "0":
                        assert b"\x1b]52;c;" + base64.b64encode(answer.encode()) + b"\x07" in output
                    else:
                        assert b"\x1b]52;" not in output
                    terminal.quit()


def compare_turns(host, frontend, server):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, server.server_port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        reference = {}
        for label, command in [("native", native), ("extension", frontend)]:
            sessions = root / label
            with Terminal([*command, "--session-dir", sessions], root / "project", env) as terminal:
                terminal.resize(38, 116)
                terminal.wait_screen("(fixture) parity-model")
                server.prompt_reply_release.clear()
                try:
                    terminal.send(b"tree fixture delayed\r")
                    terminal.wait_screen("Working…")
                    check_frame(reference, label, terminal, "pending new", b"/new\runsubmitted",
                                "unsubmitted", live=True)
                finally:
                    server.prompt_reply_release.set()
                check_frame(reference, label, terminal, "new after reply", b"", "Started new session")
                rows, _ = screen(terminal.output, *terminal.size)
                [current] = re.findall(r"Started new session ([0-9a-f-]{36})\.", "\n".join(rows))
                assert any("unsubmitted" in line for line in rows)
                terminal.send(b"\x15tree fixture second session\r")
                terminal.wait_screen("Native branch response tree fixture second session")
                terminal.quit()
            journals = [file for file in sessions.rglob("*_*.jsonl") if not file.name.endswith(".progress.jsonl")]
            assert len(journals) == 2, journals
            for path in journals:
                content = path.read_bytes()
                assert (b"Native branch response tree fixture delayed" in content) == (current not in path.name)
                assert (b"Native branch response tree fixture second session" in content) == (current in path.name)
                assert b"unsubmitted" not in content

            with Terminal([*command, "--no-session"], root / "project", env) as terminal:
                terminal.resize(38, 116)
                terminal.wait_screen("(fixture) parity-model")
                terminal.send(b"/usage\r")
                terminal.wait_screen("cache hit ratio")
                for name, keys, marker in [
                    ("open", b"\x1b[102;6uTUI", "Search: TUI"),
                    ("replace", b"\x7f\x7f\x7fe", "Search: e"),
                    ("first", b"\r", "Search: e"),
                    ("next", b"\r", "2/"),
                    ("back", b"\x1b[13;2u", "1/"),
                    ("clear", b"\x7f", "Search:"),
                ]:
                    check_frame(reference, label, terminal, f"search {name}", keys, marker)
                terminal.send(b"\x04")
                terminal.finish(0)
                terminal.assert_restored()


def compare_footer(host, frontend, port):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        reference = {}
        for mode in ("full", "context", "hidden", "auto"):
            for label, command in [("native", native), ("extension", frontend)]:
                args = [*command, "--tui-footer", mode, "--session-dir", root / label]
                with Terminal(args, root / "project", env) as terminal:
                    terminal.resize(38, 116)

                    def check(name, keys, marker):
                        check_frame(reference, label, terminal, f"footer {mode} {name}", keys, marker)

                    check("startup", b"", "Skills (0)")
                    check("draft", ("ab中" * 50 + "-ordered-input").encode(), "-ordered-input")
                    check("submit", b"\x15/usage\r", "cache hit ratio")
                    check("completion", b"/m", "Choose a model")
                    terminal.send(b"\x03")
                    terminal.quit()


def compare_shell(host, frontend, port):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        project = root / "project"
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        reference = {}
        for label, command in [("native", native), ("extension", frontend)]:
            with Terminal([*command, "--session-dir", root / label], project, env) as terminal:
                terminal.resize(54, 116)
                terminal.wait_screen("(fixture) parity-model")

                def check(name, keys, marker):
                    check_frame(reference, label, terminal, f"shell {name}", keys, marker, live=True)

                # A burst of unbracketed input should reach the same command as
                # a pasted line. Hold it open until both card views are captured.
                keys = (b"!!i=0; while [ $i -lt 25 ]; do i=$((i+1)); printf 'probe-%s\\n' \"$i\"; done; "
                        b"i=0; while [ ! -f release ] && [ $i -lt 400 ]; do sleep 0.05; i=$((i+1)); done\r")
                check("live", keys, "probe-25")
                check("expanded", b"\x0f", "probe-11")
                check("busy", b"!echo blocked\r", "A bash command is already running")
                check("busy new", b"/new\r", "before starting a new session")
                check("busy fork", b"/clone\r", "before forking a session")
                (project / "release").touch()
                check("recorded", b"", "bashExecution:")
                (project / "release").rename(root / f"{label}-release")
                check("cancel target", b"!printf 'shell-%s\\n' stop; sleep 20\r", "shell-stop")
                check("cancelled", b"\x1b", '"cancelled":true')
                terminal.quit()


def compare_durable(host, frontend, port):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        project = root / "project"
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        reference = {}
        enqueue = b'/durable {"action":"enqueue","requestId":"job-1","text":"private  example"}\r'
        for label, command in [("native", native), ("extension", frontend)]:
            def check(name, keys, marker):
                check_frame(reference, label, terminal, "durable " + name, keys, marker)

            with Terminal([*command, "--no-session"], project, env) as terminal:
                terminal.resize(66, 107)
                terminal.wait_screen("parity-model")
                check("completion", b"/dura", "explicit run view")
                check("help", b"ble help\r", "No automatic recovery or replay.")
                check("invalid request", b"/durable broken\r", 'code "invalid_request"')
                terminal.quit()
            with Terminal([*command, "--no-session"], project, env) as terminal:
                terminal.resize(58, 277)
                terminal.wait_screen("parity-model")
                check("control", b"/durable\r", "Workflow: none")
                check("index", b"/durable runs\r", "Displayed 0 of 0 verified")
                check("page", b"/durable runs-page\r", "No next cursor in this captured scope")
                check("bad cursor", b"/durable runs-page {}\r", 'code "invalid_request"')
                check("missing receipt", b'/durable {"action":"status","requestId":"missing"}\r',
                      "No current-actor/current-branch receipt")
                terminal.quit()
            with Terminal([*command, "--no-session"], project, env) as terminal:
                terminal.resize(68, 277)
                terminal.wait_screen("parity-model")
                check("enqueue", enqueue, "private  example")
                check("receipt", b'/durable {"action":"status","requestId":"job-1"}\r',
                      "Stored ACK lookup")
                rows = screen(terminal.output, *terminal.size)[0]
                guard = next(line.split("guard): ", 1)[1] for line in rows if "Original guard (" in line)
                replay = enqueue[:-2] + b',"expected":' + guard.encode() + b'}\r'
                check("repeated request", replay, "Deduplicated stored ACK")
                check("conflict", replay.replace(b"private  example", b"do not commit"), "CAS conflict")
                check("duplicate key", b'/durable {"action":"status","action":"queue"}\r',
                      'code "invalid_request"')
                assert b"item-2" not in terminal.output
                terminal.quit()
            session_dir = root / label
            args = [*command, "--session-dir", session_dir]
            with Terminal(args, project, env) as terminal:
                terminal.wait_screen("parity-model")
                terminal.send(enqueue)
                terminal.wait_screen("private  example")
                terminal.quit()
            [journal] = [p for p in session_dir.rglob("*_*.jsonl") if not p.name.endswith(".progress.jsonl")]
            with Terminal([*args, "--session", journal], project, env) as terminal:
                terminal.resize(42, 116)
                check("view entry", b"", "queue queued=1, claimed=0")
                assert b"private  example" not in terminal.output
                check("notice placement", b"/version\r", "Rust implementation")
                terminal.quit()


def compare_ephemeral(host, frontend, port):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        project = root / "project"
        sessions = project / ".rpi/sessions"
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        reference = {}
        denied = "--mini does not support saved sessions or session exports."
        for label, command in [("native", native), ("extension", frontend)]:
            for flag in ("--mini", "--no-session"):
                mini = flag == "--mini"
                with Terminal([*command, flag], project, env) as terminal:
                    terminal.resize(48, 116)

                    def check(name, keys, marker):
                        check_frame(reference, label, terminal, f"{flag} {name}", keys, marker)

                    check("header", b"", "(fixture) parity-model")
                    check("session", b"/session\r", "No sessions for this project")
                    check("close", b"\x03", "Skills (0)")
                    check("settings", b"/settings\r", "Cycle scope")
                    check("close settings", b"\x03", "Skills (0)")
                    check("clone", b"/clone\r", denied if mini else "current session ephemeral not found on disk")
                    check("name", b"/name Private\r", 'Session renamed to "Private".')
                    check("import help", b"/import\r", "Usage: /import")
                    check("import", b"/import missing\r", denied if mini else "Import source not found: missing")
                    check("empty tree", b"/tree\r", "The current session has no entries")
                    check("bad format", b"/export bad\r", "Unknown export format")
                    check("export", b"/export md\r", denied if mini else "Private.md")
                    export = project / "Private.md"
                    if mini:
                        assert not export.exists()
                    else:
                        export.rename(root / f"{label}.md")
                    check("manual", b"tree fixture ephemeral\r", "Native branch response tree fixture ephemeral")
                    check("clear", b"/clear\r", "Started a new ephemeral session")
                    check("after clear manual", b"tree fixture second\r", "Native branch response tree fixture second")
                    check("new", b"/new\r", "Started a new ephemeral session")
                    terminal.quit()
                assert not list(sessions.rglob("*.jsonl")), (label, flag)


        # A deliberate switch to a real journal changes the storage mode.
        # Mini can browse the same rows, but must leave that journal untouched.
        seed = root / "seed"
        with Terminal([*native, "--session-dir", seed], project, env) as terminal:
            terminal.wait_screen("parity-model")
            capture_frame(terminal, "saved manual", b"tree fixture saved\r", "Native branch response tree fixture saved")
            terminal.quit()
        [journal] = [p for p in seed.rglob("*_*.jsonl") if not p.name.endswith(".progress.jsonl")]
        source = project / "source.jsonl"
        shutil.copyfile(journal, source)
        skill = root / "agent/skills/example/SKILL.md"
        skill.parent.mkdir(parents=True)
        skill.write_text("---\ndescription: Local skill\ndisable-model-invocation: true\n---\nPrivate body\n")
        settings = root / "agent/settings.json"
        settings.write_text(json.dumps(dict(json.loads(settings.read_text()), quietStartup=True)))
        for label, command in [("native", native), ("extension", frontend)]:
            shutil.copytree(seed, sessions, dirs_exist_ok=True)
            saved = sessions / journal.relative_to(seed)
            for flag in ("--mini", "--no-session"):
                with Terminal([*command, flag], project, env) as terminal:
                    terminal.resize(40, 116)

                    def check(name, keys, marker):
                        check_frame(reference, label, terminal, f"{flag} {name}", keys, marker)

                    check("quiet", b"", "(fixture) parity-model")
                    check("quiet skills", b"/skills\r", "example [hidden]")
                    check("saved list", b"/session\r", "tree fixture saved")
                    if flag == "--mini":
                        check("refuse switch", b"\r", denied)
                        assert saved.read_bytes() == journal.read_bytes()
                    else:
                        check("saved switch", b"\r", "Switched to session")
                        check("saved skills", b"/skills\r", "example [hidden]")
                        check("saved manual", b"tree fixture appended\r", "Native branch response tree fixture appended")
                        assert b"tree fixture appended" in saved.read_bytes()
                    terminal.quit()
            sessions.rename(root / f"{label}-sessions")
            with Terminal([*command, "--no-session"], project, env) as terminal:
                terminal.resize(40, 116)
                terminal.wait_screen("parity-model")
                check_frame(reference, label, terminal, "incomplete import", b"/import source.jsonl\r",
                            "required progress companion is missing")
                path = f"../seed/{journal.relative_to(seed)}"
                check_frame(reference, label, terminal, "explicit import", f"/import {path}\r".encode(),
                            "Imported session from")
                assert b"tree fixture saved" in terminal.output
                terminal.quit()
            sessions.rename(root / f"{label}-imports")
            assert source.read_bytes() == journal.read_bytes()


def compare_visibility(host, frontend, port):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        project = root / "project"
        reference = {}
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        if "--extension" in frontend:
            native += ["--extension", frontend[frontend.index("--extension") + 1]]

        def skill(folder, name, desc, hidden):
            path = folder / name / "SKILL.md"
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(f"---\nname: {name}\ndescription: {desc}\n"
                            f"disable-model-invocation: {hidden}\n---\nPrivate skill body\n")

        global_dir = root / "agent/skills"
        project_dir = project / ".rpi/skills"
        skill(global_dir, "shadow", "Global version", "false")
        skill(global_dir, "manual", "Manual only", "true")
        skill(root / "extra", "extra", "Additional dir", "true")
        for label, command in [("native", native), ("extension", frontend)]:
            for case, trusted, args in [
                    ("trusted skills", True, []),
                    ("untrusted skills", False, ["--no-tools"])]:
                skill(project_dir, "shadow", "Project version", "true")
                (root / "agent/trust.json").write_text(json.dumps({str(project): trusted}))
                argv = [*command, "--session-dir", root / f"{label}-{case}",
                        "--skill", root / "extra", *args]
                with Terminal(argv, project, env) as terminal:
                    terminal.resize(43, 116)

                    def check(name, keys, marker):
                        check_frame(reference, label, terminal, f"{case} {name}", keys, marker)

                    check("header", b"", "(fixture) parity-model")
                    skill(project_dir, "shadow", "Project version", "false")
                    check("loaded flags", b"/skills\r", "Invoke with:")
                    lines = "\n".join(screen(terminal.output, *terminal.size)[0])
                    assert "manual [hidden]" in lines and "extra [hidden]" in lines, lines
                    assert ("shadow [hidden]" in lines) == trusted, lines
                    check("context", b"/context\r", "Context — loaded resources")
                    check("close", b"\r", "Invoke with:")
                    if trusted:
                        settings = root / "agent/settings.json"
                        saved = settings.read_bytes()
                        settings.write_text("{")
                        check("rejected reload", b"/reload\r", "Settings reload failed")
                        check("preserved flags", b"/context\r", "Context — loaded resources")
                        check("close after failure", b"\r", "Settings reload failed")
                        settings.write_bytes(saved)
                    check("reload", b"/reload\r", "Reloaded ")
                    check("new flags", b"/context\r", "Context — loaded resources")
                    assert "shadow [hidden]" not in "\n".join(screen(terminal.output, *terminal.size)[0])
                    terminal.send(b"\x03")
                    assert b"Private skill body" not in terminal.output
                    terminal.quit()


def compare_large_inventory(host, frontend, port):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        (root / "agent/prompts").mkdir()
        for i in range(165):
            name = f"case-{i:03d}"
            skill = root / "agent/skills" / name / "SKILL.md"
            skill.parent.mkdir(parents=True)
            flag = "disable-model-invocation: true\n" if i == 164 else ""
            skill.write_text(f"---\nname: {name}\ndescription: Fixture {i:03d}\n{flag}---\nBody stays private.\n")
        for i in range(48):
            prompt = root / f"agent/prompts/card-{i:03d}.md"
            prompt.write_text(f"---\ndescription: Fixture template {i:03d}\n---\nHello $1\n")
        reference = {}
        for label, command in [
                ("native", [host, "--native-tui", "--tui-mode", "fullscreen"]),
                ("extension", frontend)]:
            with Terminal([*command, "--session-dir", root / label], root / "project", env) as terminal:
                terminal.resize(52, 116)
                for name, keys, marker in [
                        ("large inventory", b"", "Skills (165)"),
                        ("large skills list", b"/skills\r", "Invoke with:"),
                        ("large context", b"/context\r", "Context — loaded resources"),
                        ("filter later skill", b"case-164", "Fixture 164"),
                        ("filter later template", b"\x15card-047", "Fixture template 047"),
                        ("close large context", b"\r", "Invoke with:")]:
                    check_frame(reference, label, terminal, name, keys, marker)
                assert b"Body stays private." not in terminal.output
                terminal.quit()


def compare_auth(host, frontend, port, oauth):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        if "--extension" in frontend:
            native += ["--extension", frontend[frontend.index("--extension") + 1]]
        if oauth:
            directory = root / "agent/extensions"
            directory.mkdir()
            shutil.copyfile(oauth, directory / oauth.name)
        auth = root / "agent/auth.json"
        reference = {}
        for label, command in [("native", native), ("extension", frontend)]:
            auth.unlink(missing_ok=True)
            with Terminal([*command, "--session-dir", root / label], root / "project", env) as terminal:
                terminal.resize(44, 116)
                terminal.wait_screen("(fixture) parity-model")

                def check(name, keys, marker):
                    check_frame(reference, label, terminal, name, keys, marker)

                def reload(name, keys, marker):
                    offset = len(terminal.output)
                    terminal.send(keys)
                    terminal.wait_for(b"Reloaded ", offset=offset)
                    check(name, None, marker)

                check("sign in", b"/login\r", "Log in to provider")
                if oauth:
                    check("waiting for oauth", b"zz-fixture\r", "Starting OAuth login for zz-fixture")
                    check("cancel pending oauth", b"stray\x1b", "OAuth flow cancelled.")
                    assert not auth.exists() or not json.loads(auth.read_text())
                    check("no key for oauth", b"/login ZZ-FIXTURE dummy\r", "uses OAuth. Use /login")
                    check("oauth input", b"/login\rzz-fixture\r", "Authorize the local fixture")
                    check("empty oauth response", b"\r", "OAuth input cannot be empty.")
                    check("cancel oauth", b"\x1b", "OAuth login cancelled.")
                    assert not auth.exists() or not json.loads(auth.read_text())
                    check("retry oauth", b"/login\rzz-fixture\r", "Authorize the local fixture")
                    check("rejected", b"invalid\r", "did not return credentials.")
                    assert not auth.exists() or not json.loads(auth.read_text())
                    check("restart oauth", b"/login\rzz-fixture\r", "Authorize the local fixture")
                    check("second interaction", b"next\r", "Second fixture step")
                    reload("oauth saved", b"approved\r", "OAuth credentials saved for zz-fixture")
                    assert json.loads(auth.read_text())["zz-fixture"]["type"] == "oauth"
                    check("oauth stored", b"/logout\r", "OAuth · remove saved credentials")
                    reload("oauth revoked", b"\r", "OAuth credentials revoked for zz-fixture")
                    for value in (b"do-not-display-token", b"test-access-opaque", b"test-refresh-opaque"):
                        assert value not in terminal.output
                else:
                    check("filtered login", b"ANTHROPIC", "→ Anthropic")
                    check("auth input", b"\r", "API key for anthropic")
                    check("empty key", b"\r", "cannot be empty.")
                    reload("saved key", b"parity-test-only\r", "Saved credentials for anthropic")
                    assert "anthropic" in json.loads(auth.read_text())
                    assert b"parity-test-only" not in terminal.output
                    check("stored key", b"/logout\r", "API key · remove saved credentials")
                    check("cancel removal", b"\x1b", "Saved credentials for anthropic")
                    reload("removed key", b"/logout Anthropic\r", "Removed saved credentials for anthropic")
                    check("missing provider key", b"/login OpenAI\r", "Missing API key for provider 'OpenAI'")
                    check("unknown login", b"/login wrong dummy\r", "Unknown provider 'wrong'")
                    reload("inline login", b"/login OPENAI test-only-inline\r", "Saved credentials for openai")
                    assert "test-only-inline" in auth.read_text()
                    reload("inline logout", b"/logout openai\r", "Removed saved credentials for openai")
                    reload("shortcut", b"\x1b[200~/login test-only-shortcut\x1b[201~\r", "Saved credentials for anthropic")
                    assert "test-only-shortcut" in auth.read_text()
                    reload("shortcut logout", b"/logout anthropic\r", "Removed saved credentials for anthropic")
                    if label == "extension":
                        assert b"test-only-shortcut" not in terminal.output
                        assert b"test-only-inline" not in terminal.output
                        # Slash completion leaves the separator to the user.
                        terminal.send(b"/logi\t")
                        terminal.wait_screen("/login")
                        terminal.send(b" test-only-cancel")
                        terminal.wait_screen("/login ****************")
                        terminal.send(b"\x03")
                        terminal.send(b"\x1b[A")
                        terminal.receive(.2)
                        assert b"test-only-cancel" not in terminal.output
                        assert not json.loads(auth.read_text())
                        terminal.send(b"\x03")
                assert not json.loads(auth.read_text())
                terminal.quit()


def compare_providers(host, frontend, port):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        models = root / "agent/models.json"
        prefs = root / "agent/settings.json"
        saved = [(path, path.read_bytes()) for path in (models, prefs)]
        reference = {}
        for label, command in [
                ("native", [host, "--native-tui", "--tui-mode", "fullscreen"]),
                ("extension", frontend)]:
            for path, contents in saved:
                path.write_bytes(contents)
            with Terminal([*command, "--session-dir", root / label], root / "project", env) as terminal:
                terminal.resize(38, 116)
                terminal.wait_screen("(fixture) parity-model")

                def check(name, keys, marker):
                    check_frame(reference, label, terminal, name, keys, marker)

                check("add", b"/provider add\r", "step 1/6")
                check("duplicate", b"fixture\r", "already exists")
                check("recovered id", b"second\r", "step 2/6")
                check("default protocol", b"\r", "step 3/6")
                check("bad endpoint", b"no-scheme\r", "Invalid URL")
                check("endpoint", b"http://127.0.0.1:1234/v1\r", "step 4/6")
                check("model id", b"$TEST_MODEL_KEY\r", "step 5/6")
                check("model label", b"test-1\r", "step 6/6")
                check("committed", b"Test One\r", 'Added provider "second"')
                added = json.loads(models.read_text())["providers"]["second"]
                assert added["models"][0]["id"] == "test-1"
                assert added["models"][0]["name"] == "Test One"
                assert added["apiKey"] == "$TEST_MODEL_KEY"
                check("provider menu", b"/provider\r", "- Remove provider")
                check("remove list", b"remove\r", "Enter deletes")
                check("remove provider", b"second\r", 'configuration for provider "second"')
                assert "second" not in json.loads(models.read_text())["providers"]
                assert json.loads(prefs.read_text())["defaultProvider"] == "fixture"
                check("unknown removal", b"/provider remove absent\r", "has no models.json configuration")
                check("remove default", b"/provider remove fixture\r", 'configuration for provider "fixture"')
                remaining = json.loads(prefs.read_text())
                assert not remaining.get("defaultProvider") and not remaining.get("defaultModel")
                terminal.quit()


def compare_interactions(host, frontend, port, sessions):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        if sessions:
            seed, journal = seeded_session(host, root, env)
            steps = [
                ("restore", b"", "Native branch response tree fixture branch fork"),
                ("tree leaf", b"/tree\r", "(18/18)"),
                ("tree page", b"\x1b[5~", "(7/18)"),
                ("tree filter", b"probe 2", "> probe 2"),
                ("sessions", b"\x03/session\r", "→ tree fixture probe 0"),
                ("all projects", b"\t", "-project--"),
                ("change model", b"\x03/model alternate-model\r", "Model set to fixture/alternate-model"),
                ("fork", b"/fork\r", "Forked into a new session."),
                ("rename", b"/name Test branch\r", 'Session renamed to "Test branch".'),
            ]
        else:
            steps = [
                ("startup", b"", "(fixture) parity-model"),
                ("empty copy", b"/copy\r", "Nothing to copy yet"),
                ("invalid history", b"/history invalid\r", "Usage: /history"),
                ("invalid trust", b"/trust invalid\r", "Usage: /trust"),
                ("invalid thinking", b"/thinking invalid\r", "unsupported for fixture"),
                ("invalid theme", b"/theme missing\r", "Unknown theme"),
                ("missing skill", b"/skills missing\r", "Unknown skill"),
                ("missing import", b"/import\r", "Usage: /import"),
                ("missing credential", b"/logout missing\r", "No saved credentials found for missing"),
                ("image selector", b"/images other\r", "Placeholder only"),
                ("session selector", b"\x03/session other\r", "Resume session"),
                ("unregistered command", b"\x03/unregistered fixture\r", "Unregistered slash line reached the model."),
                ("reload", b"/reload\r", "Reloaded "),
                ("empty skills", b"/skills\r", "none discovered"),
                ("version", b"/version\r", "Rust implementation"),
                ("empty logout", b"/logout\r", "No saved provider credentials"),
                ("login list", b"/login\r", "Log in to provider"),
                ("login prompt", b"\r", "API key for anthropic"),
                ("login cancel", b"\x1b", "Provider login cancelled."),
                ("providers", b"/provider\r", "Select provider"),
                ("unavailable provider", b"\x1b[A\r", "has no authenticated model"),
                ("provider selection", b"/provider fixture\r", "Provider switched to fixture"),
                ("provider id", b"/provider add\r", "step 1/6"),
                ("protocol", b"test-provider\r", "step 2/6"),
                ("protocol selection", b"\x1b[B", "→ Anthropic Messages"),
                ("base URL", b"\r", "step 3/6"),
                ("key input", b"http://127.0.0.1:1234/v1\r", "step 4/6"),
                ("cancel configuration", b"\x1b", "Provider add cancelled."),
                ("hotkeys", b"/hotkeys\r", "Keyboard Shortcuts"),
                ("help", b"/help\r", "Exit the application"),
            ]
        reference = {}
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        if not sessions and "--extension" in frontend:
            # /reload reports discovered plugin counts. Give the reference
            # the same library but keep the native terminal in charge.
            native += ["--extension", frontend[frontend.index("--extension") + 1]]
        for label, command in [("native", native), ("extension", frontend)]:
            # Opening a journal may append facts. Each UI gets the same bytes.
            session_dir = root / label
            selection = ["--session-dir", session_dir]
            if sessions:
                shutil.copytree(seed, session_dir)
                selection += ["--session", session_dir / journal]
            with Terminal([*command, *selection], root / "project", env) as terminal:
                for name, keys, marker in steps:
                    check_frame(reference, label, terminal, name, keys, marker)
                terminal.quit()


def run_suite(host, frontend, suite, ask_user):
    # Each scenario owns its model gates. A failed dialog must not leave
    # another scenario waiting on the same request.
    model = {"tools": ToolModel, "tasks": TaskModel}.get(suite, Model)
    with ThreadingHTTPServer(("127.0.0.1", 0), model) as server:
        server.prompts = []
        server.tree_requests = []
        server.finish_response = threading.Event()
        server.prompt_reply_release = threading.Event()
        server.finish_response.set()
        server.prompt_reply_release.set()
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            if suite == "ask_user":
                compare_streaming(host, frontend, server, ask_user)
            elif suite == "durable":
                compare_durable(host, frontend, server.server_port)
            elif suite == "widgets":
                compare_widgets(host, frontend, server.server_port, ask_user)
            elif suite == "tasks":
                compare_tasks(host, frontend, server.server_port, ask_user)
            elif suite == "clipboard":
                compare_clipboard(host, frontend, server)
            elif suite == "turns":
                compare_turns(host, frontend, server)
            elif suite == "footer":
                compare_footer(host, frontend, server.server_port)
            elif suite == "shell":
                compare_shell(host, frontend, server.server_port)
            elif suite == "ephemeral":
                compare_ephemeral(host, frontend, server.server_port)
            elif suite == "fork":
                compare_fork(host, frontend, server.server_port)
            elif suite == "initial":
                compare_initial(host, frontend, server)
            elif suite == "project":
                compare_project(host, frontend, server.server_port)
            elif suite == "themes":
                compare_file_theme(host, frontend, server.server_port)
            elif suite == "settings":
                compare_settings(host, frontend, server.server_port)
            elif suite == "regular":
                compare_regular(host, frontend, server.server_port)
            elif suite == "narrow":
                compare(host, frontend, (24, 42), server.server_port)
            elif suite == "startup":
                compare_startup(host, frontend, server.server_port)
            elif suite == "history":
                compare_history(host, frontend, server.server_port)
            elif suite == "notices":
                compare_notices(host, frontend, server.server_port)
            elif suite in ("auth", "oauth"):
                compare_auth(host, frontend, server.server_port, ask_user if suite == "oauth" else None)
            elif suite == "resources":
                compare_visibility(host, frontend, server.server_port)
                compare_large_inventory(host, frontend, server.server_port)
                compare_resources(host, frontend, server)
            elif suite == "providers":
                compare_providers(host, frontend, server.server_port)
            elif suite == "tools":
                compare_tools(host, frontend, server.server_port)
            elif suite in ("sessions", "controls"):
                compare_interactions(host, frontend, server.server_port, suite == "sessions")
            else:
                for dimensions in ((38, 116), (32, 80), (24, 80)):
                    compare(host, frontend, dimensions, server.server_port)
        finally:
            server.shutdown()
            worker.join()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--host", type=Path, required=True)
    suites = parser.add_mutually_exclusive_group()
    suites.add_argument("--all", type=Path, metavar="ASK_USER_LIBRARY",
                        help="run the main comparisons, including dialogs with this ask_user library")
    suites.add_argument("--ask-user", type=Path,
                        help="real ask_user library for streaming, question and queue comparison")
    suites.add_argument("--fork", action="store_true",
                        help="compare inclusive and exclusive branch boundaries at startup")
    suites.add_argument("--initial", action="store_true",
                        help="compare command line prompts and file arguments")
    suites.add_argument("--project", action="store_true",
                        help="compare trusted project settings and theme discovery")
    suites.add_argument("--themes", action="store_true",
                        help="compare file themes, live replacement, failure and recovery")
    suites.add_argument("--settings", action="store_true",
                        help="compare live settings changes, themes and persisted preferences")
    suites.add_argument("--regular", action="store_true",
                        help="compare the main-screen renderer without entering the alternate buffer")
    suites.add_argument("--narrow", action="store_true",
                        help="compare a compact 42-column viewport on a matching host")
    suites.add_argument("--startup", action="store_true",
                        help="compare the launch-time resume picker and selection")
    suites.add_argument("--history", action="store_true",
                        help="compare navigation through three native transcript pages")
    suites.add_argument("--notices", action="store_true",
                        help="compare release notes, resume and export notices on a matching host")
    suites.add_argument("--tools", action="store_true",
                        help="compare read, edit and bash cards and history with a matching host")
    suites.add_argument("--auth", action="store_true",
                        help="compare local credential prompts, save, and removal")
    suites.add_argument("--oauth", type=Path, metavar="OAUTH_FIXTURE",
                        help="compare a complete offline OAuth login and revocation")
    suites.add_argument("--durable", action="store_true",
                        help="compare native queue, receipts, runs, and view-entry notices")
    suites.add_argument("--widgets", type=Path, metavar="UI_FIXTURE",
                        help="compare extension panel layouts, voice stage and side conversations")
    suites.add_argument("--tasks", nargs=2, type=Path, metavar=("PLAN", "TODO"),
                        help="compare plan and todo tools, commands and journal restore")
    suites.add_argument("--clipboard", action="store_true",
                        help="compare OSC 52, fallback and multi-file image pastes")
    suites.add_argument("--turns", action="store_true",
                        help="compare session commands during generation and transcript search")
    suites.add_argument("--footer", action="store_true",
                        help="compare all four footer modes and unbracketed input bursts")
    suites.add_argument("--shell", action="store_true",
                        help="compare running shell cards, input, commands and cancellation")
    suites.add_argument("--ephemeral", action="store_true",
                        help="compare in-memory session controls, storage, and exports")
    suites.add_argument("--resources", action="store_true",
                        help="compare loaded resources, skill activation and prompt templates")
    suites.add_argument("--providers", action="store_true",
                        help="compare provider creation, validation, removal, and default cleanup")
    suites.add_argument("--controls", action="store_true",
                        help="compare provider dialogs, keyboard shortcuts and help on a matching host")
    suites.add_argument("--sessions", action="store_true",
                        help="compare native persisted branches and session controls on a matching host")
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--tui", type=Path)
    mode.add_argument("--extension", type=Path)
    args = parser.parse_args()
    host = args.host.resolve()
    if args.extension:
        frontend = [host, "--extension", args.extension.resolve(), "--tui", "--tui-screen=fullscreen"]
    else:
        frontend = [args.tui.resolve(), "--rpi", host, "--tui-mode", "fullscreen"]
    choices = ("default", "clipboard", "turns", "footer", "shell", "durable", "ephemeral", "fork", "initial", "project", "themes", "settings", "regular", "narrow", "startup", "sessions", "history", "controls", "auth", "providers", "resources", "notices", "tools", "ask_user")
    selected = choices if args.all else [next((key for key in (*choices[1:], "oauth", "widgets", "tasks") if getattr(args, key)), "default")]
    for suite in selected:
        run_suite(host, frontend, suite, args.all or args.ask_user or args.oauth or args.widgets or args.tasks)
