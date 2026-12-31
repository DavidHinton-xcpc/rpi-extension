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

from pty_rpc import ALT_ENTER, ALT_EXIT, Model, TAIL, Terminal, configure, fixture_png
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
        calls = getattr(self.server, "tool_calls", self.calls)
        if hasattr(self.server, "tool_calls"):
            self.server.last_context = payload["messages"]
        if count < len(calls):
            name, args = calls[count]
            if not count:
                self.delta({"content": "I'll check **demo.md**."})
            function = {"name": name, "arguments": json.dumps(args)}
            self.delta({"tool_calls": [{"index": 0, "type": "function",
                                        "id": f"tool-fixture-{count}", "function": function}]})
            if hasattr(self.server, "before_execution"):
                if not self.server.before_execution[count].wait(20) or self.server.cancelled:
                    return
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


class RetryModel(ToolModel):
    def do_POST(self):
        self.rfile.read(int(self.headers["Content-Length"]))
        self.server.attempts += 1
        if self.server.attempts == 1 or self.server.exhaust:
            self.send_response(503)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(b'{"error":{"message":"Service unavailable"}}')
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        self.delta({"content": "Recovered after retry"})
        self.send_frame({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
                         "usage": {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}})
        self.wfile.write(b"data: [DONE]\n\n")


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
    line = re.sub(r"^(  [✓●] (?:read|edit) demo\.md )\d\.\d(?=s (?:→ |[▸▾]))", r"\g<1>0.0", line)
    line = re.sub(r"^[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏] \ds (?=Retrying )", "⠋ 0s ", line)
    return re.sub(r"^(  ✓ ASK USER )\d\.\d(?=s [▸▾])", r"\g<1>0.0", line)


def capture_frame(terminal, name, keys, marker, *, live=False):
    size = terminal.size
    # The static happy stage can first paint using the viewport measured
    # while the command menu was open. Allow one 320 ms document refresh
    # plus one input poll before comparing its full geometry and styles.
    stable_for = .40 if name in ("widget pet", "widget pet-work") else .08
    if keys:
        terminal.send(keys)
    deadline = time.monotonic() + 10
    previous = None
    stable_since = None
    while True:
        terminal.receive(.08)
        lines, cursor = screen(terminal.output, *size)
        if live:
            lines = [normalized_time(line) for line in lines]
        if name in ("editor", "alignment close picker", "alignment close search",
                    "alignment close burst search"):
            ready = (lines[-4] == "" and lines[-5] == marker and "Select model" not in lines
                     and not any("Search: 0.png" in row for row in lines))
        elif isinstance(marker, re.Pattern):
            ready = any(marker.search(line) for line in lines)
        else:
            ready = any(marker in line for line in lines)
        if not keys and isinstance(marker, str) and marker.startswith("Skills ("):
            # The startup list can be visible before the RPC session is ready.
            # Hidden footer mode has no model label to synchronize on.
            ready = (ready and "─" * size[1] in lines
                     and not any("Opening native RPC session…" in row for row in lines))
            if name == "footer hidden startup":
                ready = ready and lines[-1] == "─" * size[1]
            elif name == "footer context startup":
                ready = ready and lines[-1].endswith("/project")
            else:
                ready = ready and "(fixture) parity-model" in lines[-1]
        if name in ("settled Finished tool example.", "settled Recovered after retry"):
            # The completion signal can precede the repaint that retires the
            # streamed copy. Require one committed reply before comparing cells.
            ready = (ready and sum(marker in row for row in lines) == 1
                     and not any("Working…" in row or "Retrying" in row for row in lines))
        if name == "reply":
            # The host publishes the completed reply before swapping the
            # page. Wait for the temporary /usage and /tree notices to retire.
            # The streamed and committed copies can overlap during repaint.
            ready = (ready and sum(marker in row for row in lines) == 1
                     and "↑10 ↓5" in lines[-1] and "Working" not in lines[-5]
                     and not any("cache hit ratio" in line or "no entries to navigate" in line
                                 for line in lines))
        if name.endswith((" startup turns", " manual", " fork reply", " tasks")):
            ready = ready and not any("Working…" in row for row in lines)
        if name in ("--mini manual", "--no-session manual"):
            # Wait for the completed turn to retire the earlier command notices.
            ready = (ready and "↑10 ↓5" in lines[-1]
                     and not any("Usage: /import" in row or "Unknown export format" in row
                                 for row in lines))
        if name in ("--mini close", "--no-session close", "--mini close settings",
                    "--no-session close settings", "close settings"):
            # Notices and the startup list can already be visible behind the
            # picker. Wait for the empty editor before comparing the dock.
            ready = (ready and lines[-5] == "─" * size[1] and lines[-4] == ""
                     and not any("Resume session" in row or "Cycle scope" in row for row in lines))
        if name in ("shell recorded", "shell cancelled"):
            # Both outcomes can paint the journal entry alongside the live
            # command card until user_shell_finished retires it and its notices.
            ready = (ready and not any(row.lstrip().startswith("$ ") or "before forking a session" in row
                                       for row in lines))
        # Notices can paint before the corresponding dock update.
        if name == "--mini refuse switch":
            ready = ready and "Resume session" not in lines
        if name in ("disable images", "restore images"):
            value = "false" if name == "disable images" else "true"
            ready = ready and any(re.match(rf"^→ Show images\s+{value}\b", row) for row in lines)
        if name == "durable continued page":
            ready = sum("Scanned raw records:" in line for line in lines) == 2
        if name in ("--mini export", "--mini import"):
            # Each rejected command prints the same error. Do not capture a
            # partially typed draft just because the previous notice matches.
            count = 3 if name == "--mini export" else 2
            ready = sum(marker in line for line in lines) == count
        if name in ("--mini after clear manual", "--no-session after clear manual"):
            # The first reply after /clear can paint before the reset notice retires.
            ready = (ready and "↑10 ↓5" in lines[-1]
                     and not any("Started a new ephemeral session" in line for line in lines))
        if name == "--no-session saved manual":
            # A completed reply can paint before the host retires the previous
            # page and its switch/skill notices.
            ready = ready and not any("Switched to session" in line or
                                      "Skills available" in line for line in lines)
        if name in ("first file", "last file", "quick slash down", "previous suggestion", "next suggestion",
                    "quick path Enter", "selected mid-path", "bare path Tab", "template after tab"):
            # The popup or a previous turn can contain the marker before Tab is accepted.
            ready = lines[-4].strip() == marker and "parity-model" in lines[-1]
        if name in ("skill completion", "template completion"):
            # Suggestions can already match a prefix of the submitted keystrokes.
            draft = keys.removeprefix(b"\x15").decode()
            ready = ready and lines[-4].strip() == draft
        if name == "filter" and marker == "> alternate":
            # The native picker can paint the new query in the previous
            # two-result dock. Wait for the one-result layout to settle.
            ready = (ready and lines[-3].startswith("→ alternate-model")
                     and "parity-model" in lines[-1])
        if name in ("untrusted suggestions", "trusted suggestions", "denied suggestions",
                    "approved verbose suggestions"):
            # A newly opened popup may precede the editor moving back into
            # the viewport. Require the slash and the bottom status row too.
            ready = ready and lines[-4].strip() == "/" and "parity-model" in lines[-1]
        # A full-screen dialog can resize the dock while the native reference
        # is laying it out. A status line followed by blank rows is an
        # intermediate frame. The settled frame must still match cell by cell.
        if (not live and not lines[-1]
                and terminal.output.rfind(ALT_ENTER) > terminal.output.rfind(ALT_EXIT)
                and any("0.0%/33k (auto)" in row and "parity-model" in row for row in lines[:-1])):
            ready = False
        if name == "recovered id":
            # The protocol selector is two rows taller than the ID editor.
            # Its title can appear while the dock still has the old height.
            ready = (ready and lines[-5] == "Enter selects · Esc cancels"
                     and "(fixture) parity-model" in lines[-1])
        if name == "remove provider":
            # The removal acknowledgement can precede the picker closing.
            ready = ready and not any("Enter deletes" in row for row in lines)
        if name == "endpoint close provider":
            ready = ready and "Select provider" not in lines
        if name in ("selector select nested", "selector reselect current"):
            # The model label can update while the old picker still occupies the dock.
            ready = ready and marker in lines[-1] and "Select model" not in lines
        if name in ("selector scope toggle", "selector scope restore"):
            # Filtering, toggling the checkbox and posting the notice can
            # paint separately. Require all three in the one-result picker.
            checkbox = "[x]" if name == "selector scope toggle" else "[ ]"
            ready = (ready and lines[-5] == "> par"
                     and lines[-3].startswith(f"→ {checkbox} parity-model "))
        if name == "selector navigate":
            # The query stays visible during navigation. Wait for the
            # destination row, not just the unchanged search text.
            ready = ready and any(row.startswith("→ ") and row.endswith("fixture/track-04")
                                  for row in lines)
        if name == "selector reverse scope":
            # Cycling the only valid model emits the same notice twice.
            ready = ready and sum("Model set to gateway/gateway-model" in row for row in lines) == 2
        if name.startswith("selector ") and ("cancel" in name or name == "selector close search"):
            ready = ready and not any(any(token in row for token in (
                "Select model", "Cycle scope", "Add provider · step", "Search: TUI")) for row in lines)
        if name == "alignment partial quote":
            # The editor publishes the path before the directory scan finishes.
            ready = ready and any("→ 0.png 0.png" in row for row in lines)
        if name in ("stop watching", "theme command"):
            # A native theme save can publish its notice before the submitted
            # command leaves the editor. Compare the settled prompt in both UIs.
            ready = ready and lines[-4] == "" and "parity-model" in lines[-1]
        if name == "widget panels":
            # The registration reply and the panel snapshot arrive independently.
            ready = (ready and any("Registered panel" in line for line in lines)
                     and "(fixture) parity-model" in lines[-1])
        if name == "widget clear":
            # The command acknowledgement can arrive before the host's
            # panel update. Compare only once both panels have disappeared.
            ready = ready and not any("Left monitor" in line or "Native passive panel contents" in line
                                      for line in lines)
        if name in ("clear restored name", "expanded update", "collapsed update",
                    "resume selected", "latest", "defer update") or (name == "restore" and not keys):
            # Restored messages can paint before the new session's footer.
            # The resume picker can even show the same message as a preview.
            ready = ready and "(fixture) parity-model" in lines[-1]
        if name == "completed skill":
            # The final answer can paint before the native history page replaces
            # the activation and busy notices with the committed skill input.
            ready = (ready and any("Private skill marker SNAPSHOT" in row for row in lines)
                     and not any("Activating context-check" in row or "A run is already in progress" in row
                                 for row in lines))
        if name in ("completed skill", "live skill"):
            # The settled footer totals can update a frame after the reply
            # paints. Compare the dock only once the run totals settled.
            settled = "↑20 ↓10" if name == "completed skill" else "↑30 ↓15"
            ready = ready and settled in lines[-1]
        if name == "regular reply":
            # The transient "Started new session" note retires with the
            # native history reload, a frame after the reply and totals.
            ready = ready and not any("Started new session" in line for line in lines)
        if name == "regular follow-up":
            # Token totals can update before the previous /usage notice retires.
            ready = (ready and not any("cache hit ratio" in line for line in lines)
                     and sum("Native branch response tree fixture second" in line for line in lines) == 1)
        if name == "cancel removal":
            # The saved-key notice is already visible behind the logout picker.
            ready = ready and not any("Log out provider" in row or "Enter removes" in row
                                      for row in lines)
        if name == "regular recall":
            ready = ready and sum("tree fixture second" in line for line in lines) >= 3
        if name == "resume clear filter":
            ready = ready and "  Filter:" in lines
        if name == "unregistered command":
            ready = (ready and "↑10 ↓5" in lines[-1]
                     and not any("Working…" in line or "Unknown theme" in line for line in lines))
        if name == "filtered login":
            # The selection already matches while the query is still a prefix.
            ready = ready and f"> {keys.decode()}" in lines
        if name in ("filter later skill", "filter later template"):
            # /skills already lists the target behind the picker. Match the
            # selected result only after the full filter has been entered.
            query = keys.removeprefix(b"\x15").decode()
            ready = (f"> {query}" in lines
                     and any(row.startswith("→ ") and marker in row for row in lines))
        if name in ("dismiss context", "trusted skills close", "untrusted skills close",
                    "trusted skills close after failure", "close large context"):
            # The previous /skills or /reload notice remains visible behind /context.
            ready = ready and "Context — loaded resources" not in lines
        if name == "settled question":
            ready = ready and "↑20 ↓10" in lines[-1] and any('✓ ask_user "' in line for line in lines)
        if name in ("settled question", "draft sent", "queue complete"):
            ready = ready and not any("Working…" in line for line in lines)
        complete = terminal.output.rfind(b"\x1b[?2026l") > terminal.output.rfind(b"\x1b[?2026h")
        # Two consecutive PTY reads can drain a single burst immediately.
        # For static scenes require a full polling interval of stable cells
        # after a complete frame. Live scenes intentionally keep animating.
        now = time.monotonic()
        if not (ready and complete):
            stable_since = None
        elif previous != (lines, cursor) or stable_since is None:
            stable_since = now
        elif live or now - stable_since >= stable_for:
            break
        previous = (lines, cursor)
        assert now < deadline, (name, marker, lines)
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
    # Both /think and /images have a selection arrow but no editable caret.
    choice_list = any("Placeholder only" in line or "Off — No reasoning" in line
                      for line in lines)
    if not visible and (cursor[1] == size[1] or choosing or startup_list or protocol_list
                        or settings or waiting or choice_list):
        cursor = None
    return lines, (visible, cursor), screen(terminal.output, *size, styles=True)


def capture(command, root, env, size, *, fresh=None):
    frames = {}
    with Terminal([*command, "--no-session"], root / "project", env) as terminal:
        terminal.resize(*size)
        launch = capture_frame(terminal, "launch", b"", "parity-model")
        # Host #604 adds a launch-only migration notice. Test the launch
        # separately, then exercise the entire viewport including the logo.
        if fresh is None:
            fresh = any("built-in TUI no longer" in line for line in launch[0])
        if fresh:
            terminal.send(b"/new\r")
            terminal.wait_screen("Started a new ephemeral session")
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
            if name == "reply":
                # A streamed delta can coexist with the committed message
                # before the host finishes the turn. Check the final frame.
                offset = len(terminal.output)
                terminal.send(keys)
                terminal.wait_for(b"\x1b]7501;state=done:", offset=offset, visible=False)
                keys = b""
            frames[name] = capture_frame(terminal, name, keys, marker)
            if name == "reply":
                assert sum(marker in row for row in frames[name][0]) == 1, frames[name][0]
        terminal.quit()
    return launch, fresh, frames


def compare(host, frontend, size, port):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        native_cmd = [host, "--native-tui", "--tui-mode", "fullscreen"]
        launch, fresh, native = capture(native_cmd, root, env, size)
        other, _, extension = capture(frontend, root, env, size, fresh=fresh)
        if fresh:
            # On short terminals the notice scrolls the first logo rows
            # away. Anchor the shared header at its bottom separator.
            def startup(frame):
                rows, cursor, styles = frame
                end = rows.index("─" * size[1]) + 1
                return list(zip(rows, styles))[:end], list(zip(rows, styles))[-5:], cursor
            header, dock, caret = startup(launch)
            actual, controls, position = startup(other)
            assert header == actual[-len(header):], ("startup header", size)
            assert dock == controls and caret == position, ("startup editor", size)
            assert not any("built-in TUI" in row for row in other[0])
            print("PASS", size, "startup with native migration notice")
        for name, (expected, cursor, native_styles) in native.items():
            actual, position, extension_styles = extension[name]
            expected, native_styles = settings_with_tidy(expected, native_styles)
            assert actual == expected, (name, expected, actual)
            assert position == cursor, (name, cursor, position)
            differences = [(row, col, native_styles[row][col], extension_styles[row][col])
                           for row in range(size[0]) for col in range(size[1])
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


def settings_with_tidy(lines, styles):
    """Project the additional last setting into the native ten-row viewport."""
    if not any("Default think" in line or "Terminal prog" in line for line in lines):
        return lines, styles
    for i, line in enumerate(lines):
        count = re.fullmatch(r"  \((\d+)/(1[2-5])\)", line)
        if not count:
            continue
        selected, total = map(int, count.groups())
        lines, styles = lines.copy(), styles.copy()
        lines[i] = f"  ({selected}/{total + 1})"
        if selected > total - 4:
            # The added row scrolls the first item out at the end. Reuse the
            # native styling of another unselected boolean, including padding.
            sample = next(j for j in range(i - 10, i) if re.match(r"  .{25} (true|false) ", lines[j]))
            row = styles[sample]
            end = lines[sample].index(" ", 28)
            tidy = "  Tidy mode                 false Group finished tool calls (Ctrl+O expands all)"
            colors = row[:28] + [row[28]] * 5 + [row[end]] + [row[end+1]] * (len(tidy) - 34)
            lines[i-10:i] = lines[i-9:i] + [tidy]
            styles[i-10:i] = styles[i-9:i] + [colors + [()] * (len(row) - len(colors))]
        return lines, styles
    return lines, styles


def compare_tool_extras(name, expected, colors, lines, styles):
    """Validate extension-only additions, retaining the native cell comparison."""
    # The read fixture has one line while streaming and four in saved sessions.
    single = name.startswith("preview ") or name == "settled Finished tool example."
    for i, line in enumerate(lines):
        if line.startswith(("  ✓ read demo.md ", "  ✓ edit demo.md ")) and line.endswith(" ▸"):
            note = " → +1/-1" if "edit" in line else (" → 1 line" if single else " → 4 lines")
            assert line.endswith(note + " ▸"), (name, line)
            start = len(line) - len(note) - 2
            lines[i] = line[:start] + " ▸"
            # Move the chevron back with its actual style, then pad the panel.
            row = styles[i]
            styles[i] = row[:start] + row[start + len(note):] + [row[-1]] * len(note)

    summaries = [i for i, line in enumerate(lines) if "↻ Worked for " in line]
    if name in ("settled Finished tool example.", "settled cards", "settled toggle"):
        assert len(summaries) == 1 and lines[summaries[0]].endswith(" · 3 tool calls"), (name, lines)
    if name in ("restored cards", "restored toggle", "shell command", "excluded shell command"):
        assert not summaries, (name, lines)
    if not summaries:
        return expected, colors
    # The extension adds a summary and one spacer. They consume unused rows
    # above the editor first, then scroll that many rows off the top.
    for i in reversed(summaries):
        assert re.fullmatch(r"   ↻ Worked for \d+(?:ms|s|m \d+s|h \d+m) · "
                            r"(?:1 tool call|(?:[2-9]|[1-9]\d+) tool calls)", lines[i]), lines[i]
        assert not lines[i + 1], (name, lines[i:i + 2])
        del lines[i:i + 2], styles[i:i + 2]
    end = len(expected) - 5  # editor border, input, border and two footer rows
    extra = len(expected) - len(lines)
    for clipped in range(extra + 1):
        stop = end - (extra - clipped)
        if not any(expected[stop:end]) and expected[clipped:stop] + expected[end:] == lines:
            return expected[clipped:stop] + expected[end:], colors[clipped:stop] + colors[end:]
    raise AssertionError((name, expected, lines))


def check_frame(reference, label, terminal, name, keys, marker, *, live=False, leaf=None):
    lines, cursor, styles = capture_frame(terminal, name, keys, marker, live=live)
    if name in ("pending new", "new after reply") or name.startswith(("alignment ", "regular ")):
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
    expected, colors = settings_with_tidy(expected, colors)
    expected, colors = compare_tool_extras(name, expected, colors, lines, styles)
    delta = [(row, left, right) for row, (left, right) in enumerate(zip(expected, lines))
             if left != right]
    assert not delta, (name, delta[:5])
    assert position == cursor, (name, position, cursor)
    diff = [(i, j, old, new) for i, row in enumerate(colors)
            for j, (old, new) in enumerate(zip(row, styles[i])) if old != new]
    assert not diff, (name, "style", diff[:5])
    print("PASS", terminal.size, name)


def compare_regular(host, frontend, port):
    migration_notice = False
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
                if label == "native":
                    lines, _, _ = capture_frame(terminal, "native startup", b"", "parity-model")
                    migration_notice = any("The built-in TUI no longer receives updates" in line
                                           for line in lines)
                if migration_notice:
                    # #604 recommends switching away from the built-in frontend
                    # only on launch. Compare the entire first fresh session.
                    terminal.wait_screen("parity-model")
                    terminal.send(b"/new\r")
                    terminal.wait_screen("Started new session")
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
                                     if not p.name.endswith(".progress.jsonl")
                                     and any(json.loads(row).get("type") == "message"
                                             for row in p.read_bytes().splitlines())]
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
        settle("multiple", 'value"}]', "typed fixture response")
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


def compare_live(host, frontend, server, retry):
    """Stop at points which disappear as soon as the host finishes the turn."""
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, server.server_port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        if retry:
            settings = root / "agent/settings.json"
            data = json.loads(settings.read_text())
            data["retry"] = {"enabled": True, "maxRetries": 2, "baseDelayMs": 3500}
            settings.write_text(json.dumps(data))
        reference = {}
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        for label, command in [("native", native), ("extension", frontend)]:
            path = root / "project/demo.md"
            path.write_text("violet value\n")
            server.attempts = 0
            server.exhaust = False
            server.cancelled = False
            server.before_execution = [threading.Event() for _ in ToolModel.calls]
            with Terminal([*command, "--no-session"], root / "project", env) as terminal:
                terminal.resize(52, 116)
                terminal.wait_screen("(fixture) parity-model")
                terminal.send(b"/new\r")
                terminal.wait_screen("Started a new ephemeral session")
                offset = len(terminal.output)
                if retry:
                    check_frame(reference, label, terminal, "retry delay", b"retry example\r",
                                "Retrying (1/2) in 3s", live=True)
                    terminal.wait_screen("Retrying (1/2) in 2s")
                    marker = "Recovered after retry"
                else:
                    terminal.send(b"tool example\r")
                    try:
                        for gate, marker in zip(server.before_execution,
                                                ("● read demo.md", "● edit demo.md", "$ printf")):
                            check_frame(reference, label, terminal, "preview " + marker,
                                        b"", marker, live=True)
                            if "edit" in marker:
                                assert path.read_text() == "violet value\n"
                            gate.set()
                    finally:
                        for gate in server.before_execution:
                            gate.set()
                    marker = "Finished tool example."
                terminal.wait_for(b"\x1b]7501;state=done:", offset=offset, visible=False)
                if retry:
                    assert server.attempts == 2
                    terminal.wait_screen(marker)
                check_frame(reference, label, terminal, "settled " + marker, b"", marker)
                lines, _ = screen(terminal.output, *terminal.size)
                assert sum(marker in line for line in lines) == 1, lines
                assert not any("Retrying" in line or "Service unavailable" in line for line in lines), lines

                if retry:
                    terminal.send(b"/new\r")
                    terminal.wait_screen("Started a new ephemeral session")
                    server.attempts = 0
                    server.exhaust = True
                    offset = len(terminal.output)
                    terminal.send(b"exhaust retries\r")
                    terminal.wait_screen("Retrying (2/2)")
                    terminal.wait_for(b"\x1b]7501;state=error:", offset=offset, visible=False)
                    check_frame(reference, label, terminal, "retry exhausted", b"", "Service unavailable")
                    lines, _ = screen(terminal.output, *terminal.size)
                    assert server.attempts == 3
                    assert sum("Service unavailable" in line for line in lines) == 1, lines

                # Interrupt the same phase in a fresh turn. A preview must not
                # leave a running card, and backoff must not send another request.
                terminal.send(b"/new\r")
                terminal.wait_screen("Started a new ephemeral session")
                server.attempts = 0
                server.before_execution[0].clear()
                terminal.send(b"cancel example\r")
                terminal.wait_screen("Retrying (1/2)" if retry else "● read demo.md")
                terminal.send(b"retained draft")
                terminal.wait_screen("retained draft")
                offset = len(terminal.output)
                terminal.send(b"\x1b")
                try:
                    status = b"error" if retry else b"idle"
                    terminal.wait_for(b"\x1b]7501;state=" + status + b":", offset=offset, visible=False)
                    check_frame(reference, label, terminal, "cancel pending", b"", "retained draft")
                    lines, _ = screen(terminal.output, *terminal.size)
                    assert not any("Retrying" in line or "● read" in line or "Working…" in line
                                   for line in lines), lines
                    if retry:
                        assert server.attempts == 1
                finally:
                    server.cancelled = True
                    server.before_execution[0].set()
                terminal.send(b"\x15")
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
                    collapsed = "✓ read demo.md → 4 lines ▸" if label == "extension" else "✓ read demo.md ▸"
                    expanded = "✓ read demo.md ▾"
                    check_frame(reference, label, terminal, f"{prefix} cards", b"",
                                expanded if restore else collapsed)
                    check_frame(reference, label, terminal, f"{prefix} toggle", b"\x0f",
                                collapsed if restore else expanded)
                    if restore:
                        # Wrapping can split the shell command at its space.
                        # The output field still identifies the completed row.
                        check_frame(reference, label, terminal, "shell command",
                                    b"!printf hello\r", '"output":"hello"')
                        check_frame(reference, label, terminal, "excluded shell command",
                                    b"!!printf private\r", '"output":"private"')
                    terminal.quit()


def check_tidy(host, frontend, server):
    """The same cards must survive folding, search, reload and disabling Tidy."""
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, server.server_port, version)
        env["PI_CLIPBOARD_OSC52"] = "1"
        (root / "agent/.setup_done").touch()
        prefs = root / "agent/settings.json"
        project = root / "project"
        (project / "demo.md").write_text("violet value\n")
        (project / "other.md").write_text("needle-098\n" + "a" * 33 + "REFLOWKEYWORD" + "b" * 35 + "\n")
        (project / "target.md").write_text("before-write\n")

        def pause(label):
            return ("bash", {"command": f"touch started-{label}; printf 'ready-%s\\n' {label}; i=0; "
                             f"while [ ! -f release-{label} ] && [ $i -lt 300 ]; "
                             "do sleep .1; i=$((i+1)); done"})

        calls = [ToolModel.calls[0], ("read", {"path": "other.md"}), pause("tidy"),
                 ToolModel.calls[1], ("write", {"path": "target.md", "content": "after-write\n"}),
                 pause("write"), ("bash", {"command": "printf failed-tidy; exit 9"}), ToolModel.calls[0]]
        command = [*frontend, "--session-dir", root / "sessions"]
        folded = "▸ 3 calls · read ×2 · bash ×1"

        def rows():
            return screen(terminal.output, *terminal.size)[0]

        def click(text):
            line = next(i for i, row in enumerate(rows(), 1) if text in row)
            terminal.send(f"\x1b[<0;6;{line}M\x1b[<0;6;{line}m".encode())

        def select(label, text, motion=True):
            y, row = next((i, row) for i, row in enumerate(rows(), 1) if label in row)
            x = row.index(text) + 1
            end = x + len(text) - 1
            offset = len(terminal.output)
            drag = f"\x1b[<32;{end};{y}M" if motion else ""
            terminal.send(f"\x1b[<0;{x};{y}M{drag}".encode())
            return f"\x1b[<0;{end};{y}m".encode(), offset

        def paused_drag(label, text):
            y, row = next((i, row) for i, row in enumerate(rows(), 1) if label in row)
            x = row.index(text) + 1
            _, offset = select(label, text)
            # Observe both the highlight and its removal by the idle timer.
            # Do not infer the gesture state from a fixed sleep.
            for expected in (True, False):
                deadline = time.monotonic() + 6
                while True:
                    terminal.receive(.06)
                    styles = screen(terminal.output, *terminal.size, styles=True)
                    if bool(dict(styles[y-1][x-1]).get(7)) == expected:
                        break
                    assert time.monotonic() < deadline, (expected, rows())
            assert b"\x1b]52;" not in terminal.output[offset:]
            return x, y, offset

        def copied(text, offset):
            payload = b"\x1b]52;c;" + base64.b64encode(text.encode()) + b"\x07"
            terminal.wait_for(payload, offset=offset, visible=False)
            assert terminal.output[offset:].count(b"\x1b]52;") == 1

        def toggle(enabled):
            terminal.send(b"/settings\r\x1b[A")
            terminal.wait_screen("→ Tidy mode")
            terminal.send(b" ")
            value = str(enabled).lower()
            terminal.wait_screen(f"→ Tidy mode                 {value} Group finished tool calls")
            assert json.loads(prefs.read_text())["tuiTidyMode"] is enabled
            terminal.send(b"\x03")

        with Terminal(command, project, env) as terminal:
            terminal.resize(58, 116)
            terminal.wait_screen("(fixture) parity-model")
            original = prefs.read_bytes()
            # A lost release must not freeze output, even with Tidy off.
            terminal.send(b"\x1b[<0;8;14M/tid")
            terminal.wait_screen("→ /tidy Show Tidy mode")
            terminal.send(b"y\r")
            terminal.wait_screen("Tidy mode is off.", timeout=5)
            assert prefs.read_bytes() == original
            terminal.send(b"/tidy on off\r")
            terminal.wait_screen("Usage: /tidy on|off")
            assert prefs.read_bytes() == original
            terminal.send(b"/tidy on\r")
            terminal.wait_screen("Tidy mode is on.")
            assert json.loads(prefs.read_text())["tuiTidyMode"] is True
            terminal.quit()

        # The timer and the selected filename share one row. Hold the
        # preview until both the timer tick and clipboard write are observed.
        with Terminal([*frontend, "--no-session"], project, env) as terminal:
            terminal.resize(48, 116)
            terminal.wait_screen("(fixture) parity-model")
            gate = threading.Event()
            server.before_execution = [gate]
            server.cancelled = False
            server.tool_calls = [ToolModel.calls[0]]
            try:
                terminal.send(b"read file\r")
                terminal.wait_screen("● read demo.md")
                y, line = next((i, row) for i, row in enumerate(rows(), 1) if "● read demo.md" in row)
                x = line.index("demo.md") + 1
                offset = len(terminal.output)
                terminal.send(f"\x1b[<0;{x};{y}M".encode())
                times = set()
                deadline = time.monotonic() + 6
                while len(times) < 2:
                    terminal.receive(.1)
                    tick = re.search(r"● read demo\.md (\d+\.\ds)", rows()[y-1])
                    if tick:
                        times.add(tick[1])
                    assert time.monotonic() < deadline, (times, rows())
                terminal.send(f"\x1b[<32;{x+6};{y}M\x1b[<0;{x+6};{y}m".encode())
                copied("demo.md", offset)
                gate.set()
                terminal.wait_screen("Finished tool example.")
                terminal.quit()
            finally:
                gate.set()
                del server.before_execution, server.tool_calls

        # Reopen with the setting saved by the command. Keep command notices
        # out of the live drag fixture, which deliberately pauses scrolling.
        with Terminal(command, project, env) as terminal:
            terminal.resize(58, 116)
            terminal.wait_screen("(fixture) parity-model")
            toggle(False)
            toggle(True)
            server.tool_calls = calls
            try:
                terminal.send(b"tidy fixture\r\x1b[<0;8;14M")
                terminal.wait_screen("ready-tidy", timeout=10)
                terminal.send(b"\x1b[<0;8;14m")
                terminal.wait_screen("▸ 2 calls · read ×2")
                # Start a drag only after an unrelated Bash clock has changed.
                # A full-viewport equality check would discard this gesture.
                y, row = next((i, row) for i, row in enumerate(rows(), 1) if "tidy fixture" in row)
                x = row.index("tidy fixture") + 1
                offset = len(terminal.output)
                terminal.send(f"\x1b[<0;{x};{y}M".encode())
                times = set()
                deadline = time.monotonic() + 6
                while len(times) < 2:
                    terminal.receive(.1)
                    times.update(r.strip() for r in rows() if re.fullmatch(r"● \d+\.\ds", r.strip()))
                    assert time.monotonic() < deadline, (times, rows())
                assert rows()[y-1] == row
                terminal.send(f"\x1b[<32;{x+11};{y}M\x1b[<0;{x+11};{y}m".encode())
                copied("tidy fixture", offset)
                terminal.send(b"\x1b[F")  # Resume follow-end after selection.
                # Keep the same query while the matching Bash output moves
                # from a running card to a group. Enter must still find it.
                terminal.send(b"/find ready-tidy\r")
                terminal.wait_screen("Search: ready-tidy")
                terminal.wait_screen("1/1")
                # This call will fold while the mouse is down. Use the next
                # process as a barrier, independent of the held screen rows.
                release, offset = select("release-tidy", "release-tidy")
                terminal.wait_for(b"\x1b[7m", offset=offset, visible=False)
                (project / "release-tidy").touch()
                deadline = time.monotonic() + 10
                while not (project / "started-write").exists():
                    assert time.monotonic() < deadline, rows()
                    terminal.receive(.05)
                # The next tool must become visible even if Up never arrives.
                # Thawing the view must refresh the search and must not write
                # to the clipboard until the matching release arrives.
                terminal.wait_screen("ready-write", timeout=6)
                terminal.wait_screen("▾ 3 calls · read ×2 · bash ×1")
                terminal.wait_screen("+ 1│ after-write")
                assert any(re.search(r"Search: ready-tidy +1/1$", row) for row in rows()), rows()
                assert b"\x1b]52;" not in terminal.output[offset:]
                terminal.send(release)
                copied("release-tidy", offset)
                # The second Bash call is still running. Compare completed
                # live frames so the timer and spinner cannot prevent readiness.
                lines, _, _ = capture_frame(terminal, "tidy live search", b"\r",
                                            re.compile(r"Search: ready-tidy +1/1$"), live=True)
                assert any(row.strip() == "ready-tidy" for row in lines), lines
                lines, _, _ = capture_frame(terminal, "tidy live close", b"\x1b", folded, live=True)
                assert not any("Search: ready-tidy" in row for row in lines), lines
                # Once the live Bash row folds, moving a paused endpoint
                # must not extend the old selection into undisplayed text.
                x, y, offset = paused_drag("release-write", "release-write")
                (project / "release-write").touch()
                terminal.wait_screen("8 tool calls · bash ×3 · read ×3 · edit ×1 · write ×1", timeout=10)
                assert "release-write" not in rows()[y-1]
                terminal.send(f"\x1b[<0;{x+16};{y}m\x18".encode())
                terminal.wait_screen("Copied last reply to the clipboard.")
                assert terminal.output[offset:].count(b"\x1b]52;") == 1
            finally:
                (project / "release-tidy").touch()
                (project / "release-write").touch()
                del server.tool_calls
            terminal.wait_screen(folded)
            terminal.wait_screen("✓ edit demo.md")
            terminal.wait_screen("+ 1│ green value")
            terminal.wait_screen("+ 1│ after-write")
            terminal.wait_screen("✗ bash")
            terminal.wait_screen("▸ 1 call · read ×1")
            terminal.wait_screen("Finished tool example.")
            results = [m["content"] for m in server.last_context if m["role"] == "tool"]
            assert len(results) == len(calls) and "needle-098" in str(results[1])
            assert folded not in str(server.last_context)
            assert not any("needle-098" in row for row in rows())
            # Keyboard search supersedes an unfinished press. A late release
            # must not reopen a group or leave the previous counter on screen.
            y = next(i for i, row in enumerate(rows(), 1) if folded in row)
            terminal.send(f"\x1b[<0;5;{y}M/find needle-098\r".encode())
            terminal.wait_screen("Search: needle-098")
            capture_frame(terminal, "tidy release during search", f"\x1b[<0;5;{y}m".encode(),
                          re.compile(r"Search: needle-098 +1/1$"))
            terminal.wait_screen("│ needle-098")
            capture_frame(terminal, "tidy close search", b"\x1b", folded)
            assert not any("needle-098" in row for row in rows()), rows()
            for term, label in [("2 lines", "read other.md → 2 lines"), ("exit 0", "→ exit 0")]:
                terminal.send(f"/find {term}\r".encode())
                terminal.wait_screen(label)
                terminal.wait_screen("1/1" if term == "2 lines" else "1/2")
                capture_frame(terminal, "tidy close label search", b"\x1b", folded)
            # A soft wrap splits this term at 42 columns. Resizing alone must
            # reveal it and update the counter without changing the query.
            terminal.resize(58, 42)
            capture_frame(terminal, "tidy wrapped search", b"/find REFLOWKEYWORD\r", "No matches")
            terminal.resize(58, 116)
            capture_frame(terminal, "tidy reflow", b"", re.compile(r"Search: REFLOWKEYWORD +1/1$"))
            terminal.wait_screen("│ ▾ ✓ read other.md")
            capture_frame(terminal, "tidy close reflow", b"\x1b", folded)
            # A coalesced release at the origin cancels a paused drag. The
            # next copy must fall back to the answer, not the abandoned text.
            x, y, offset = paused_drag(folded, "read")
            terminal.send(f"\x1b[<0;{x};{y}m\x18".encode())
            terminal.wait_for(b"\x1b]52;c;", offset=offset, visible=False)
            start = terminal.output.index(b"\x1b]52;c;", offset) + len(b"\x1b]52;c;")
            terminal.wait_for(b"\x07", offset=start, visible=False)
            assert b"Finished tool example." in base64.b64decode(terminal.output[start:terminal.output.index(7, start)])
            # Ctrl+X emits OSC 52 before the notice changes the scroll position.
            capture_frame(terminal, "tidy after cancelled drag", b"", "Copied last reply to the clipboard.")
            # A stable frame still permits extension after the idle interval.
            x, y, offset = paused_drag("Finished tool example.", "Finished")
            terminal.send(f"\x1b[<0;{x+12};{y}m".encode())
            copied("Finished tool", offset)
            # A drag on a clickable header must still copy the selected text.
            for motion in (True, False):
                release, offset = select(folded, "read", motion)
                terminal.send(release)
                copied("read", offset)
                assert any(folded in row for row in rows())
            click(folded)
            terminal.wait_screen("│ ▸ ✓ read other.md")
            click("│ ▸ ✓ read other.md")
            terminal.wait_screen("args: path=other.md")
            terminal.wait_screen("│ needle-098")
            assert not any("args: path=demo.md" in row for row in rows())
            click("│ ▾ ✓ read other.md")
            terminal.wait_screen("│ ▸ ✓ read other.md")
            click("▾ 3 calls")
            terminal.wait_screen(folded)
            capture_frame(terminal, "tidy path matches", b"/find other.md\r", re.compile(r"Search: other.md +1/2$"))
            capture_frame(terminal, "tidy path close", b"\x1b", folded)
            release, offset = select("Finished tool example.", "Finished tool")
            terminal.send(release)
            copied("Finished tool", offset)
            terminal.send(b"\x0f")
            terminal.wait_screen("args: path=demo.md")
            offset = len(terminal.output)
            terminal.send(b"\x18")
            copied("Finished tool", offset)
            # A new Shift+Left selection wins over the retained mouse text.
            # Editor copies go to the kill ring, not to the OSC 52 clipboard.
            offset = len(terminal.output)
            terminal.send(b"typed draft" + b"\x1b[1;2D" * 3 + b"\x18\x05\x19")
            terminal.wait_screen("typed draftaft")
            assert b"\x1b]52;" not in terminal.output[offset:]
            terminal.send(b"\x15")
            for term, count in [("2 lines", 1), ("exit 0", 2), ("other.md", 2), ("+1/-1", 2)]:
                capture_frame(terminal, "tidy expanded search", f"/find {term}\r".encode(),
                              re.compile(rf"Search: {re.escape(term)} +1/{count}$"))
                capture_frame(terminal, "tidy expanded close", b"\x1b", "args: path=demo.md")
            terminal.send(b"\x0f")
            terminal.wait_screen(folded)
            terminal.resize(42, 42)
            terminal.wait_screen(folded)
            assert b"\x1b_pi:z" not in terminal.output
            terminal.quit()

        journals = [p for p in (root / "sessions").rglob("*.jsonl") if not p.name.endswith(".progress.jsonl")]
        journal, = [p.read_text() for p in journals if "needle-098" in p.read_text()]
        assert folded not in journal and "tuiTidyMode" not in journal
        regular = ["regular" if v == "fullscreen" else "--tui-screen=regular"
                   if v == "--tui-screen=fullscreen" else v for v in command]
        with Terminal([*regular, "--continue"], project, env) as terminal:
            # Keep all eight expanded cards and the settings menu in the
            # main-screen fixture's viewport (it has no scrollback buffer).
            terminal.resize(104, 116)
            terminal.wait_screen(folded)
            terminal.wait_screen("Finished tool example.")
            terminal.send(b"\x0f")
            terminal.wait_screen("args: path=other.md")
            terminal.send(b"\x0f")
            terminal.wait_screen(folded)
            toggle(False)
            terminal.wait_screen("✓ read other.md → 2 lines ▸")
            assert not any(folded in row for row in rows())
            terminal.send(b"/tidy on\r")
            terminal.wait_screen("Tidy mode is on.")
            terminal.wait_screen(folded)
            terminal.send(b"/tidy off\r")
            terminal.wait_screen("Tidy mode is off.")
            terminal.wait_screen("✓ read other.md → 2 lines ▸")
            assert not any(folded in row for row in rows())
            assert json.loads(prefs.read_text())["tuiTidyMode"] is False
            terminal.quit()
        with Terminal([*command, "--continue"], project, env) as terminal:
            terminal.resize(104, 116)
            terminal.wait_screen("✓ read other.md → 2 lines ▸")
            terminal.send(b"/tidy\r")
            terminal.wait_screen("Tidy mode is off.")
            terminal.quit()
        print("PASS Tidy toggle, live grouping, diffs, errors, search, copy and restored history")


def compare_session_filter(host, frontend, server, *, matching_host=False):
    """A late exact hit must beat a provisional fuzzy match before accepting Enter."""
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, server.server_port, version)
        (root / "agent/.setup_done").touch()
        project, seed = root / "project", root / "seed"
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        target = "tree fixture legacyzzzx uniqueonly"
        current = "tree fixture l e g a c y z z z x"
        # Build real journals and their progress companions once. More than
        # 32 newer sessions put both search terms outside the first page.
        with Terminal([*native, "--session-dir", seed], project, env) as terminal:
            terminal.wait_screen("(fixture) parity-model")
            prompts = [target, *(f"tree fixture filler {i}" for i in range(33)), current]
            for index, text in enumerate(prompts):
                if index:
                    terminal.send(b"/new\r")
                    terminal.wait_screen("Started new session")
                offset = len(terminal.output)
                # Keep the seed together, then verify the exact input reached
                # the tree fixture before waiting on its completion marker.
                count = len(server.prompts)
                terminal.send(b"\x1b[200~" + text.encode() + b"\x1b[201~\r")
                deadline = time.monotonic() + 20
                while len(server.prompts) == count and time.monotonic() < deadline:
                    terminal.receive(.05)
                assert server.prompts[count:] == [text], (index, text, server.prompts[count:])
                terminal.wait_for(b"\x1b]7501;state=done:", offset=offset, visible=False)
            terminal.quit()

        journals = [p.relative_to(seed) for p in seed.rglob("*_*.jsonl")
                    if not p.name.endswith(".progress.jsonl")]
        assert len(journals) == 35
        [old] = [p for p in journals if target in (seed / p).read_text()]
        [active] = [p for p in journals if current in (seed / p).read_text()]
        wheel_down = b"\x1b[<65;20;12M"
        cases = [
            ("fuzzy", b"/session\rlegacyzzzx", b"\r"),
            ("unique", b"/resume\runiqueonly", b"\r"),
            ("scope", b"/session\runiqueonly", b"\t\r"),
            ("settled", b"/session\rlegacyzzzx", b"\r"),
            ("navigate", b"/session\rlegacyzzzx", b"\x1b[B\r"),
            ("escape", b"/resume\runiqueonly", b"\x1b"),
            ("startup", b"legacyzzzx", b"\t\r"),
            # A wheel event belongs to the transcript in /session and to
            # the list during startup, even while older pages are loading.
            ("wheel", b"/session\rlegacyzzzx", wheel_down + b"\r"),
            ("startup wheel", b"legacyzzzx", wheel_down + b"\r"),
        ]
        if matching_host:
            query = b"junk\x15uniqonly" + b"\x1b[D" * 4 + b"\x1b[200~\x1b[31mue\x1b[0m\x1b[201~"
            cases.append(("startup edit", query, b"\r"))
        for label, command in [("native", native), ("extension", frontend)]:
            for case, query, accept in cases:
                startup = case.startswith("startup")
                dest = root / f"{label}-{case}"
                shutil.copytree(seed, dest)
                server.tree_requests.clear()
                argv = [*command, "--session-dir", dest]
                if startup:
                    if "--tui" in argv:
                        argv[argv.index("--tui")] = "--tui=resume"
                    else:
                        argv.append("--resume")
                else:
                    argv.extend(["--session", dest / active])
                with Terminal(argv, project, env) as terminal:
                    terminal.wait_screen("Filter:" if startup else f"Native branch response {current}")
                    if case in ("settled", "scope", "wheel", "startup edit"):
                        terminal.send(query)
                        terminal.wait_screen("Filter: uniqueonly" if case == "startup edit" else f"→ {target}")
                        terminal.send(accept)
                    else:
                        # A single PTY write is essential. Waiting for the
                        # popup here hides the lost-Enter race.
                        terminal.send(query + accept)
                    stay = case in ("navigate", "escape", "startup wheel")
                    if startup:
                        terminal.wait_screen(f"Native branch response {current if stay else target}", timeout=12)
                    elif case == "escape":
                        # Esc cannot be adjacent to a letter (Alt+letter).
                        terminal.send(b"\x1b[200~ready\x1b[201~")
                        terminal.wait_screen("ready")
                        terminal.send(b"\x15")
                    offset = len(terminal.output)
                    probe = f"tree fixture delivery {case}"
                    terminal.send((probe + "\r").encode())
                    terminal.wait_screen(f"Native branch response {probe}", timeout=12)
                    # A streamed reply can appear while /quit would still be queued.
                    terminal.wait_for(b"\x1b]7501;state=done:", offset=offset, visible=False)
                    users = [m["content"] for m in server.tree_requests[-1] if m["role"] == "user"]
                    assert users == [current if stay else target, probe], (label, case, users)
                    terminal.quit()
                # A matching editor label alone cannot prove where the request landed.
                written = [p for p in journals if probe in (dest / p).read_text()]
                expected = active if stay else old
                assert written == [expected], (label, case, expected, written)
                print("PASS", label, "paged session filter", case)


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
                # A long temporary path may wrap the error between words.
                check("theme deleted", None, "read theme file")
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

                def toggle(name, label, value, keys=down + b" "):
                    # Moving the cursor can paint the old value first. Wait
                    # for the setting itself to change before comparing cells.
                    check(name, keys, re.compile(rf"^→ {re.escape(label)}\s+{re.escape(value)}(?:\s|$)"))

                check("settings menu", b"/settings\r", "Cycle scope")
                check("hide thinking", down * 4 + b" ", "Thinking blocks hidden.")
                check("disable images", down + b"\r", "Inline images disabled.")
                check("restore images", b" ", "images will stay as text placeholders")
                check("cache notices", down + b" ", "Cache miss notices enabled.")
                toggle("quiet startup", "Quiet startup", "true")
                toggle("collapse notes", "Collapse changelog", "true")
                toggle("terminal progress", "Terminal progress", "false")
                check("copy selection", down + b" ", "Copy on select disabled.")
                toggle("double escape", "Double-escape action", "fork")
                toggle("editor padding", "Editor padding", "2")
                toggle("max suggestions", "Autocomplete max items", "7")
                toggle("disable HTTP timeout", "HTTP idle timeout", "disabled")
                for expected in ("30s", "1m", "5m"):
                    toggle("timeout " + expected, "HTTP idle timeout", expected, b" ")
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
                check_frame(reference, label, terminal, "saved timeout", b"\x1b[A" * (1 if label == "native" else 2), re.compile(r"^→ HTTP idle timeout +300s +Idle gap allowed"))
                terminal.send(b"\x03")
                terminal.quit()


def check_auto_send(command, project, env, server, label):
    """The fixture arms a one-second deadline on an appended editor draft."""
    draft = "tree fixture editor bridge"
    server.echo_input = True
    try:
        for case, key in [("cursor", b"\x1b[D"), ("edit", b"x"), ("busy", None), ("idle", None)]:
            server.prompts.clear()
            with Terminal([*command, "--no-session"], project, env) as terminal:
                terminal.wait_screen("(fixture) parity-model")
                if case == "busy":
                    server.finish_response.clear()
                    terminal.send(b"hold active\r")
                    terminal.wait_screen("Received input [hold active]")
                terminal.send(b"/rpc_ui_fixture\r")
                terminal.wait_screen(draft)
                if case != "busy":
                    terminal.wait_screen("any key to edit", timeout=3)
                if key:
                    terminal.send(key)
                if case == "idle":
                    terminal.wait_screen(f"Received input [{draft}]")
                else:
                    # Let the deadline pass even if the text never changed.
                    deadline = time.monotonic() + 1.25
                    while time.monotonic() < deadline:
                        terminal.receive(.05)
                if case == "busy":
                    offset = len(terminal.output)
                    server.finish_response.set()
                    terminal.wait_for(b"\x1b]7501;state=done:", offset=offset, visible=False)
                    terminal.wait_screen("↑10 ↓5")
                    # Observe the first idle input polls before any cleanup keystrokes.
                    deadline = time.monotonic() + .25
                    while time.monotonic() < deadline:
                        terminal.receive(.05)
                if case != "idle":
                    # A deferred send on settlement would empty the editor.
                    expected = draft + ("x" if case == "edit" else "")
                    lines, cursor = screen(terminal.output, *terminal.size)
                    assert lines[-4].strip() == expected, (label, case, lines[-5:])
                    assert "Auto-send in" not in lines[-1], lines[-1]
                    if case == "cursor":
                        assert cursor[1] == len(draft), cursor
                    terminal.send(b"\x05\x15")
                terminal.quit()
                expected_prompts = {"idle": [draft], "busy": ["hold active"]}.get(case, [])
                assert server.prompts == expected_prompts, (label, case, server.prompts)
                print("PASS", label, "auto-send", case)
    finally:
        server.finish_response.set()
        server.echo_input = False


def compare_widgets(host, frontend, server, fixture):
    port = server.server_port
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
            check_auto_send(command, root / "project", env, server, label)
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

        # Tidy is frontend-only. Use a real side thread plus a fresh loopback
        # provider to check that both panes still own their respective clicks.
        with ThreadingHTTPServer(("127.0.0.1", 0), ToolModel) as tools:
            worker = threading.Thread(target=tools.serve_forever, daemon=True)
            worker.start()
            try:
                tools.tool_calls = [("read", {"path": "example.txt"})] * 2
                side_root = root / "tidy-side"
                side_env = configure(side_root, tools.server_port, version)
                side_env["PI_CLIPBOARD_OSC52"] = "1"
                (side_root / "agent/.setup_done").touch()
                (side_root / "agent/extensions").mkdir()
                shutil.copyfile(fixture, side_root / "agent/extensions" / fixture.name)
                (side_root / "project/example.txt").write_text("split fixture\n")
                with Terminal(frontend, side_root / "project", side_env) as terminal:
                    terminal.resize(60, 116)
                    terminal.wait_screen("(fixture) parity-model")
                    terminal.send(b"/tidy on\r")
                    terminal.wait_screen("Tidy mode is on.")
                    terminal.send(b"inspect fixture\r")
                    terminal.wait_screen("2 tool calls")
                    def rail_click(lines, text):
                        y, line = next((i, row) for i, row in enumerate(lines, 1) if text in row)
                        x = line.index(text) + 1
                        return f"\x1b[<0;{x};{y}M\x1b[<0;{x};{y}m".encode()

                    for name, marker in [("panels", "Native passive panel contents"),
                                         ("rails", "Right monitor"), ("move", "Left monitor")]:
                        lines, _, _ = capture_frame(terminal, f"tidy {name}",
                                                    f"/rpc_ui_fixture {name}\r".encode(), marker)
                    y, line = next((i, row) for i, row in enumerate(lines, 1) if "▸ 2 calls" in row)
                    assert line.index("▸ 2 calls") > 6, lines
                    # The left rail must not claim the transcript's old hit area.
                    blank = f"\x1b[<0;6;{y}M\x1b[<0;6;{y}m".encode()
                    lines, _, _ = capture_frame(terminal, "tidy rail blank", blank, "▸ 2 calls")
                    for before, after in [("▸ 2 calls", "▾ 2 calls"),
                                          ("▸ ✓ read example.txt", "args: path=example.txt"),
                                          ("▾ 2 calls", "▸ 2 calls")]:
                        lines, _, _ = capture_frame(terminal, "tidy rail click", rail_click(lines, before), after)
                        assert any("Left monitor" in row for row in lines), lines
                    capture_frame(terminal, "tidy clear rails", b"/rpc_ui_fixture clear\r", "Removed panels")
                    lines, _, _ = capture_frame(terminal, "tidy open side", b"/rpc_ui_fixture side\r", "Enter ask")
                    for before, after in [("▸ 2 calls", "▾ 2 calls"), ("▾ 2 calls", "▸ 2 calls")]:
                        y = next(i for i, row in enumerate(lines, 1) if before in row)
                        click = f"\x1b[<0;6;{y}M\x1b[<0;6;{y}m".encode()
                        # The group header and side hint can arrive in separate
                        # PTY reads. Require both in the same completed frame.
                        lines, _, _ = capture_frame(terminal, "tidy split click", click, after)
                        assert any(after in row for row in lines), lines
                        assert any("Enter ask" in row for row in lines), lines
                    # A cross-pane release cancels the main drag. Ctrl+X must
                    # copy the last answer, never the abandoned selection.
                    offset = len(terminal.output)
                    terminal.send(f"\x1b[<0;5;{y}M\x1b[<32;9;{y}M\x1b[<0;92;{y}m\x18".encode())
                    terminal.wait_screen("Copied last reply to the clipboard.")
                    assert terminal.output[offset:].count(b"\x1b]52;") == 1
                    terminal.send(b"\x1b[<0;92;35M\x1b[<0;92;35mside draft")
                    terminal.wait_screen("side draft")
                    terminal.send(b"\x1b")
                    terminal.wait_screen("Esc abort · /help")
                    terminal.quit()
                print("PASS Tidy group clicks and side question focus")
            finally:
                tools.shutdown()
                worker.join()


def compare_selection(host, frontend, port):
    """Drag over a known header label. OSC 52 stays inside the PTY."""
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        prefs = root / "agent/settings.json"
        original = json.loads(prefs.read_text())
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        reference = {}
        for label, command in [("native", native), ("extension", frontend)]:
            for automatic, limit in [(False, "0"), (False, "3"), (True, "0"), (True, "3")]:
                prefs.write_text(json.dumps(dict(original, fullscreenCopyOnSelect=automatic)))
                settings = dict(env, PI_CLIPBOARD_OSC52="1", RPI_OSC52_MAX_ENCODED_LENGTH=limit)
                with Terminal([*command, "--no-session"], root / "project", settings) as terminal:
                    terminal.wait_screen("(fixture) parity-model")
                    terminal.send(b"/new\r")
                    terminal.wait_screen("Started a new ephemeral session")
                    terminal.send(b"kept draft")
                    terminal.wait_screen("kept draft")
                    lines, _ = screen(terminal.output, *terminal.size)
                    text = "Enter send"
                    y, row = next((i, line) for i, line in enumerate(lines, 1) if text in line)
                    x = row.index(text) + 1
                    end = x + len(text) - 1
                    drag = f"\x1b[<0;{x};{y}M\x1b[<32;{end};{y}M\x1b[<0;{end};{y}m".encode()
                    offset = len(terminal.output)
                    terminal.send(drag + (b"" if automatic else b"\x18"))
                    marker = "Selection kept; press Ctrl+X to retry."
                    if limit == "0":
                        payload = b"\x1b]52;c;" + base64.b64encode(text.encode()) + b"\x07"
                        terminal.wait_for(payload, offset=offset, visible=False)
                        marker = "kept draft" if automatic else "Copied selection to the clipboard."
                    name = f"selection auto={automatic} limit={limit}"
                    check_frame(reference, label, terminal, name, b"", marker)
                    assert terminal.output[offset:].count(b"\x1b]52;") == int(limit == "0")
                    # A second shortcut must use the same selection on success and failure.
                    offset = len(terminal.output)
                    terminal.send(b"\x18")
                    if limit == "0":
                        terminal.wait_for(payload, offset=offset, visible=False)
                    else:
                        terminal.wait_for(b"Selection kept", offset=offset)
                        assert b"\x1b]52;" not in terminal.output[offset:]
                    terminal.send(b"\x15")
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
        (project / "sub").mkdir()
        for path in ("file one.png", "file two.png", "sub/dotless", "drop.png"):
            (project / path).write_bytes(base64.b64decode(png))
        gif = "R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw=="
        (project / "sample.gif").write_bytes(base64.b64decode(gif))
        # Hosts with the same version can advertise different RPC profiles.
        # Inspect the selected binary's handshake independently of the client.
        handshake = subprocess.check_output(
            [host, "--mode", "rpc", "--no-session", "--local-only", "--offline"],
            input="", cwd=project, env=env, text=True, timeout=15)
        ready = json.loads(handshake.splitlines()[0])
        assert ready["type"] == "ready" and ready["promptContent"]["contentBlocksVersion"] == 1
        original_gif = ready["semantics"].get("promptImageFormats") == "gif-webp-v1"
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        reference = {}
        for label, command in [("native", native), ("extension", frontend)]:
            with Terminal([*command, "--no-session"], project, env) as terminal:
                terminal.wait_screen("(fixture) parity-model")
                for path in ("drop.png", "sub/dotless", "./sample.gif"):
                    keys = b"\x1b[200~" + path.encode() + b"\x1b[201~"
                    check_frame(reference, label, terminal, "attach " + path, keys, "attached to the next prompt")
                terminal.send(b"tree fixture image formats\r")
                terminal.wait_screen("Native branch response tree fixture image formats")
                user = [m for m in server.tree_requests[-1] if m["role"] == "user"][-1]
                urls = [p["image_url"]["url"] for p in user["content"] if p["type"] == "image_url"]
                assert len(urls) == 3 and urls[:2] == ["data:image/png;base64," + png] * 2
                if label == "native" or original_gif:
                    assert urls[2] == "data:image/gif;base64," + gif
                else:
                    # Only an older RPC frontend converts the first frame.
                    mime, encoded = urls[2].split(",", 1)
                    assert mime == "data:image/png;base64"
                    converted = base64.b64decode(encoded, validate=True)
                    assert converted.startswith(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR" + b"\0\0\0\1" * 2)
                    assert converted.endswith(b"\0\0\0\0IEND\xaeB\x60\x82")
                terminal.quit()
            with Terminal([*command, "--no-session"], project, env) as terminal:
                terminal.wait_screen("(fixture) parity-model")
                server.echo_input = True
                try:
                    terminal.send(b"\x1b[200~drop.png\x1b[201~\r")
                    terminal.wait_screen("Received input []")
                    terminal.send(b"\x1b[200~drop.png\x1b[201~/new\r")
                    terminal.wait_screen("Started a new ephemeral session")
                    terminal.send(b"inspect\x1b\r")
                    terminal.wait_screen("Received input [inspect]")
                    for request, text in zip(server.tree_requests[-2:], ("", "inspect"), strict=True):
                        user = [m for m in request if m["role"] == "user"][-1]
                        first, image = user["content"]
                        assert first == {"type": "text", "text": text}, user
                        assert image["image_url"]["url"] == "data:image/png;base64," + png
                    terminal.quit()
                    print("PASS image-only message and staged image across /new")
                finally:
                    server.echo_input = False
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


def compare_selectors(host, frontend, server, *, matching_host=False):
    """Replay transitions that a single screenshot of /model cannot exercise."""
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, server.server_port, version)
        env.pop("NO_COLOR", None)
        if matching_host:
            env["TERM_PROGRAM"] = "Apple_Terminal"
        (root / "agent/.setup_done").touch()
        settings = root / "agent/settings.json"
        prefs = json.loads(settings.read_text())
        prefs.update(keybindings={"app.clear": "f2", "app.interrupt": "f3"},
                     scopedModels=["fixture/missing-model"])
        settings.write_text(json.dumps(prefs))
        catalog = root / "agent/models.json"
        data = json.loads(catalog.read_text())
        providers = data["providers"]
        fixture = providers["fixture"]
        template = fixture["models"][0]
        # These are literal catalog strings, independent of the active model.
        fixture["models"].extend([
            dict(template, id="tag (current)", name="Custom (current)"),
            dict(template, id="family/chat:v2", name="Nested"),
            dict(template, id="strange/", name=""),
            dict(template, id="odd:", name=""),
        ])
        fixture["models"].extend(
            dict(template, id=f"track-{i:02}", name=f"中文 模型 {i}" if i % 3 == 0 else f"Long name {i}")
            for i in range(14))
        providers["fixture-extra"] = dict(fixture, models=[dict(template, id="track-09", name="另一个")])
        providers["gateway"] = dict(fixture, api="anthropic-messages",
                                    models=[dict(template, id="gateway-model")])
        catalog.write_text(json.dumps(data))
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        reference = {}
        for label, command in [("native", native), ("extension", frontend)]:
            with Terminal([*command, "--no-session"], root / "project", env) as terminal:
                terminal.resize(38, 116)
                terminal.wait_screen("(fixture) parity-model")

                def check(name, keys, marker):
                    check_frame(reference, label, terminal, "selector " + name, keys, marker)

                check("fresh", b"/new\r", "Started a new ephemeral session")
                check("stale scope", b"\x10", "Model set to fixture/parity-model")
                check("model", b"/model\r", "Select model")
                check("nested ID", b"family/chat:v2", "> family/chat:v2")
                check("select nested", b"\r", "(fixture) v2")
                check("reopen current", b"\x0c", "fixture/family/chat:v2 (current)")
                # Enter must reselect this row even though an earlier ID ends
                # in the same text as the selection marker.
                before = len(terminal.output)
                terminal.send(b"\r")
                terminal.wait_for(b"Model set to fixture/family/chat:v2", offset=before)
                check("reselect current", b"", "(fixture) v2")
                check("scope focus", b"/scoped-models\r", "Cycle scope")
                # Updating a checkbox must preserve both the row and the
                # insertion point. Toggle back to keep the saved scope intact.
                check("scope toggle", b"par\x1b[D\r", "fixture/parity-model added")
                check("scope insert", b"i", "> pair")
                check("scope restore", b"\x7f\r", "fixture/parity-model removed")
                check("scope cancel", b"\x1b", "Ctrl+P cycle scope: fixture/missing-model")
                check("restore model", b"/model parity-model\r", "(fixture) parity-model")
                check("model filter", b"/model\r", "Select model")
                text = "中文 模型".encode()
                if matching_host:
                    text = b"\x1b[200~" + text + b"\x1b[201~"
                check("Chinese", text, "> 中文 模型")
                for height, width in [(14, 39), (30, 99)]:
                    terminal.resize(height, width)
                    check(f"resize {width}", b"", "> 中文 模型")
                check("filter", b"\x15track-0", "> track-0")
                check("navigate", b"\x1b[B" * 7 + b"\x1b[6~", "> track-0")
                check("middle", b"\x1b[D" * 3 + b"x", "> tracxk-0")
                check("restore", b"\x7f", "> track-0")
                check("no matches", b"\x15unmatched\r", "> unmatched")
                check("clear binding", b"\x1bOQ", "> unmatched")
                check("interrupt binding", b"\x1bOR", "> unmatched")
                check("cancel", b"\x1b", "(fixture) parity-model")
                check("ambiguous", b"/model track-09\r", "Select model")
                check("cancel ambiguity", b"\x03", "(fixture) parity-model")
                check("qualified", b"/model fixture-extra/track-09\r", "(fixture-extra) track-09")
                check("alias", b"/model Anthropic/GATEWAY-MODEL\r", "(gateway) gateway-model")
                check("reverse scope", b"\x1b[112;6u", "(gateway) gateway-model")
                for cmd, marker in [("settings", "Cycle scope"), ("provider add", "step 1/6")]:
                    check(cmd, f"/{cmd}\r".encode(), marker)
                    check(cmd + " rebound keys", b"\x1bOQ\x1bOR", marker)
                    check(cmd + " cancel", b"\x1b", "(gateway) gateway-model")
                check("search", b"\x1b[102;6uTUI", "Search: TUI")
                if matching_host:
                    check("repeat search", b"\x1b[102;6u", "Search: TUI")
                check("close search", b"\x1b", "(gateway) gateway-model")
                if matching_host:
                    terminal.resize(54, 116)
                    check("custom hotkeys", b"/hotkeys extended\r", "Abort a running prompt")
                terminal.quit()
            persisted = json.loads(settings.read_text())
            assert persisted["defaultProvider"] == "fixture" and persisted["defaultModel"] == "parity-model"
            assert persisted["scopedModels"] == prefs["scopedModels"]
            assert not server.tree_requests and not server.prompts


def compare_model_endpoints(host, frontend, server):
    """Ambiguous selector rows must never silently switch to a different backend."""
    with tempfile.TemporaryDirectory() as directory, ThreadingHTTPServer(("127.0.0.1", 0), Model) as other:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, server.server_port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        settings = root / "agent/settings.json"
        prefs = json.loads(settings.read_text())
        prefs["scopedModels"] = ["foomodel"]
        settings.write_text(json.dumps(prefs))
        catalog = root / "agent/models.json"
        data = json.loads(catalog.read_text())
        providers = data["providers"]
        for name, title, port in [("MyProvider", "FirstDistinct", server.server_port),
                                  ("myprovider", "SecondDistinct", other.server_port)]:
            model = dict(providers["fixture"]["models"][0], id="foomodel", name=title)
            providers[name] = dict(providers["fixture"], models=[model], baseUrl=f"http://127.0.0.1:{port}/v1")
        catalog.write_text(json.dumps(data))
        other.prompts = []
        other.tree_requests = []
        other.echo_input = True
        other.finish_response = threading.Event()
        other.finish_response.set()
        worker = threading.Thread(target=other.serve_forever, daemon=True)
        worker.start()
        try:
            native = [host, "--native-tui", "--tui-mode", "fullscreen"]
            reference = {}
            for label, command in [("native", native), ("extension", frontend)]:
                other.prompts.clear()
                server.prompts.clear()
                with Terminal([*command, "--no-session"], root / "project", env) as terminal:
                    terminal.wait_screen("(fixture) parity-model")

                    def check(name, keys, marker):
                        check_frame(reference, label, terminal, "endpoint " + name, keys, marker)

                    check("new", b"/new\r", "Started a new ephemeral session")
                    check("deduplicate", b"/model MyProvider/foomodel\r", "FirstDistinct")
                    assert not any("SecondDistinct" in line for line in screen(terminal.output, *terminal.size)[0])
                    check("ambiguous", b"\r", "Model FirstDistinct not found in catalog.")
                    check("settings", b"/settings\r", "Cycle scope")
                    check("default picker", b"\x1b[B\rfoomodel", "FirstDistinct")
                    check("ambiguous default", b"\r", "Model FirstDistinct not found.")
                    assert "(fixture) parity-model" in screen(terminal.output, *terminal.size)[0][-1]
                    check("cycle first", b"\x10", "Model set to MyProvider/foomodel")
                    check("cycle second", b"\x10", "Model set to myprovider/foomodel")
                    check("provider", b"/provider\r", "Select provider")
                    lines, _ = screen(terminal.output, *terminal.size)
                    rows = [line for line in lines if "(current)" in line]
                    assert len(rows) == 1 and rows[0].startswith("→ myprovider "), rows
                    # Numeric counts are display metadata, not search terms.
                    check("provider count", b"model(s)", "No matching items")
                    check("close provider", b"\x03", "Model set to myprovider/foomodel")
                    offset = len(terminal.output)
                    terminal.send(b"tree fixture endpoint\r")
                    terminal.wait_for(b"\x1b]7501;state=done:", offset=offset, visible=False)
                    terminal.wait_screen("Received input [tree fixture endpoint]")
                    assert other.prompts == ["tree fixture endpoint"] and not server.prompts
                    terminal.quit()
                persisted = json.loads(settings.read_text())
                assert persisted["defaultProvider"] == "fixture" and persisted["defaultModel"] == "parity-model"
                print("PASS", label, "case-sensitive provider delivery")
        finally:
            other.shutdown()
            worker.join()


def compare_turns(host, frontend, server, *, burst=False):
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
                # Start both sides after the native-only startup notice. Keep
                # both subsequent journals under test, including future leaks
                # into the empty launch session.
                launch_files = set(sessions.rglob("*_*.jsonl"))
                terminal.send(b"/new\r")
                terminal.wait_screen("Started new session")
                def visible_session():
                    rows, _ = screen(terminal.output, *terminal.size)
                    return re.findall(r"Started new session ([0-9a-f-]{36})\.", "\n".join(rows))
                [initial_id] = visible_session()
                server.prompt_reply_release.clear()
                try:
                    # In burst mode the editor has already received the next
                    # command by the time the previous submit is processed.
                    following = b"/new\runsubmitted"
                    terminal.send(b"tree fixture delayed\r" + (following if burst else b""))
                    terminal.wait_screen("Working…")
                    check_frame(reference, label, terminal, "pending new", b"" if burst else following,
                                "unsubmitted", live=True)
                finally:
                    server.prompt_reply_release.set()
                # The renderer may repaint just the changed suffix of the UUID.
                deadline = time.monotonic() + 15
                while not any(value != initial_id for value in visible_session()):
                    assert time.monotonic() < deadline, screen(terminal.output, *terminal.size)
                    terminal.receive(.1)
                check_frame(reference, label, terminal, "new after reply", b"", "Started new session")
                rows, _ = screen(terminal.output, *terminal.size)
                [current] = visible_session()
                assert current != initial_id
                assert any("unsubmitted" in line for line in rows)
                terminal.send(b"\x15tree fixture second session\r")
                terminal.wait_screen("Native branch response tree fixture second session")
                terminal.quit()
            journals = [file for file in sessions.rglob("*_*.jsonl") if not file.name.endswith(".progress.jsonl")]
            assert len(set(journals) - launch_files) == 2, journals
            for path in journals:
                content = path.read_bytes()
                if path in launch_files:
                    assert b"tree fixture" not in content and b"unsubmitted" not in content
                    continue
                assert (b"Native branch response tree fixture delayed" in content) == (current not in path.name)
                assert (b"Native branch response tree fixture second session" in content) == (current in path.name)
                assert b"unsubmitted" not in content

            with Terminal([*command, "--no-session"], root / "project", env) as terminal:
                terminal.resize(38, 116)
                terminal.wait_screen("(fixture) parity-model")
                terminal.send(b"/new\r")
                terminal.wait_screen("ephemeral session (--no-session)")
                terminal.send(b"/usage\r")
                terminal.wait_screen("cache hit ratio")
                for name, keys, marker in [
                    ("open", b"\x1b[102;6uTUI", re.compile(r"Search: TUI +1/[1-9]\d*$")),
                    ("replace", b"\x7f\x7f\x7fe", re.compile(r"Search: e +1/[1-9]\d*$")),
                    ("first", b"\r", re.compile(r"Search: e +1/[1-9]\d*$")),
                    ("next", b"\r", re.compile(r"Search: e +2/[1-9]\d*$")),
                    ("back", b"\x1b[13;2u", re.compile(r"Search: e +1/[1-9]\d*$")),
                    ("clear", b"\x7f", re.compile(r"Search:$")),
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
                    check_frame(reference, label, terminal, f"shell {name}", keys, marker,
                                live=name not in ("recorded", "cancelled"))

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
                # The payload is visible in the editor before submission.
                check("enqueue", enqueue, 'Mutation committed ACK: action "enqueue"')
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
                terminal.wait_screen('Mutation committed ACK: action "enqueue"')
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


def wait_for_removal(terminal, path, *fields):
    """The same success notice can already be visible from a previous removal."""
    deadline = time.monotonic() + 10
    while True:
        data = json.loads(path.read_text())
        if all(field not in data for field in fields):
            return
        assert time.monotonic() < deadline, (path.name, fields)
        terminal.receive(.05)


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

                def reload(name, keys, marker, *, after=None):
                    terminal.send(keys)
                    if name == "shortcut logout":
                        wait_for_removal(terminal, auth, "anthropic")
                    # Saving and removing the same provider twice leaves the
                    # earlier marker and its completed reload on screen.
                    if after:
                        terminal.wait_screen(marker, after=after)
                    # Diff rendering can reuse the "Reload" prefix of
                    # "Reloading" and emit only "ed ..." for the settled row.
                    terminal.wait_screen("Reloaded ", after=marker)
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
                    reload("shortcut", b"\x1b[200~/login test-only-shortcut\x1b[201~\r",
                           "Saved credentials for anthropic", after="Removed saved credentials for openai")
                    assert "test-only-shortcut" in auth.read_text()
                    reload("shortcut logout", b"/logout anthropic\r",
                           "Removed saved credentials for anthropic", after="Saved credentials for anthropic")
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
                # The command acknowledges the models.json deletion before
                # the settings transaction has necessarily finished.
                wait_for_removal(terminal, prefs, "defaultProvider", "defaultModel")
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
                # The first few entries scroll off as the catalog grows.
                ("help", b"/help\r", "Reload extensions, skills, prompts"),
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
                    if name == "sessions":
                        # Finish resizing before the session picker opens. In particular,
                        # do not send a redundant SIGWINCH alongside the scope-toggle Tab.
                        width = max(116, len(str(root)) + 60)
                        if terminal.size[1] != width:
                            terminal.resize(38, width)
                    check_frame(reference, label, terminal, name, keys, marker)
                terminal.quit()


def verify_cell_logo(frontend, project, env):
    # Reconstruct ink from SGR, independent of the font and of TERM_PROGRAM
    # propagation through the SSH client.
    for variables in (dict(TERM_PROGRAM="Apple_Terminal"), dict(SSH_CONNECTION="fixture")):
        with Terminal(frontend, project, dict(env, **variables)) as terminal:
            for width in (116, 42, 80):
                terminal.resize(38, width)
                lines, _, styles = capture_frame(terminal, "cell logo", b"", "parity-model")
                rows = 6 if width == 42 else 8
                offset = 1 if width == 42 else 23
                assert all(not row for row in lines[:rows]), lines[:rows]
                assert "interactive TUI" in lines[rows], lines[:rows + 2]
                # The P stem must span all six rows with no gap. The i dot
                # is isolated, and no reversed spaces bleed into the header.
                ink = [[bool(dict(cell).get(7)) for cell in row] for row in styles]
                assert all(all(row[offset+10:offset+13]) for row in ink[:6])
                assert ink[0][offset+22] and not ink[1][offset+22] and ink[2][offset+22]
                assert not any(ink[rows])
                if rows == 8:
                    assert all(any(row[1:19]) and not any(row[19:23]) for row in ink[:8])
            terminal.quit()
        print("PASS cell logo and resize", next(iter(variables)))


def compare_host_alignment(host, frontend, server):
    """Cross-repo cases requiring both image batches and original GIF/WebP."""
    server.echo_input = True
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, server.server_port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        project = root / "project"
        (project / "list").mkdir()
        for name in ("xyz.txt", "list/one.rs", "list/other.rs", "中文示例.md"):
            (project / name).touch()
        catalog = root / "agent/models.json"
        models = json.loads(catalog.read_text())
        models["providers"]["fixture"]["models"][0]["input"] = ["text", "image"]
        catalog.write_text(json.dumps(models))
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        verify_cell_logo(native, project, env)
        verify_cell_logo(frontend, project, env)
        # Exercise cell ink even in CI, where TERM_PROGRAM is usually unset.
        env["TERM_PROGRAM"] = "Apple_Terminal"
        images = {f"{i}.png": fixture_png(i, side=2) for i in range(3)}
        images["tiny.gif"] = base64.b64decode("R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==")
        images["two words.webp"] = base64.b64decode("UklGRhoAAABXRUJQVlA4TA0AAAAvAAAAEAcQERGIiP4HAA==")
        (project / "broken.png").write_bytes(images["0.png"][:17])
        (project / "corrupt.png").write_bytes(images["0.png"][:50])
        for path, data in images.items():
            (project / path).write_bytes(data)
        (project / "alias.png").symlink_to("0.png")
        reference = {}
        for label, command in [("native", native), ("extension", frontend)]:
            server.prompts.clear()
            server.tree_requests.clear()
            folder = root / label
            with Terminal([*command, "--session-dir", folder], project, env) as terminal:
                terminal.resize(38, 116)
                terminal.wait_screen("(fixture) parity-model")

                def check(name, keys, marker):
                    check_frame(reference, label, terminal, "alignment " + name,
                                keys, marker, live=True)

                # The host may show a one-time migration banner at startup.
                check("new", b"/new\r", "Started new session")
                paste_image = b"\x1b[200~0.png\x1b[201~"
                check("picker paste", b"/model\r\x1b[200~alternate\x1b[201~", "alternate-model")
                check("picker path", paste_image, "alternate0.png")
                # The footer is already present under the picker. Wait for
                # the editor before sending another ESC-prefixed sequence.
                check("close picker", b"\x1b", "─" * terminal.size[1])
                search_image = b"\x1b[102;6u" + paste_image
                check("search paste", search_image, "Search: 0.png")
                check("close search", b"\x1b", "─" * terminal.size[1])
                # Send both ESC bytes in one PTY write. The first dismisses
                # the picker, the second starts Ctrl+Shift+F. The path belongs
                # to search even when the entire paste arrives in that write.
                check("burst picker", b"/model\r" + paste_image, "> 0.png")
                check("burst search paste", b"\x1b" + search_image, "Search: 0.png")
                check("close burst search", b"\x1b", "─" * terminal.size[1])
                rows, _ = screen(terminal.output, *terminal.size)
                assert not any("Dropped images attached" in row for row in rows), rows
                # Without the search shortcut, Esc followed immediately by a
                # bracketed paste must route the image to the editor instead.
                check("reopen picker", b"/model\r", "Select model")
                check("staged", b"\x1b" + paste_image, "Dropped images attached")
                # An image-only draft is not empty. Ctrl+D must not quit.
                terminal.send(b"\x04")
                # Removing an attachment is always local, even when empty.
                # A marker already visible in the transcript cannot
                # distinguish a settled frame from an in-flight second edit.
                check("detach", b"/detach-images\r/detach-images\rremoved", " removed")
                terminal.send(b"\x15")
                check("bad body", b"\x1b[200~corrupt.png\x1b[201~keep draft\r",
                      "contentBlocks[1]: image body is invalid")
                assert screen(terminal.output, *terminal.size)[0][-4].strip() == "keep draft"
                terminal.send(b"\x15/detach-images\r")
                missing = "12345678-0000-0000-0000-000000000000"
                check("missing", f"/fork {missing}\r".encode(), f"entry {missing} not found")
                check("quoted file", b'@"xyz"\x1b[D\r', '@"xyz.txt"')
                check("quoted directory", b'\x15@"list/"\x1b[D\t', '@"list/one.rs"')
                check("quoted CJK", '\x15@"中文x"\x1b[D\x1b[D\x1b[B\r'.encode(), '@"中文示例.md"')
                check("next directory", b'\x15@"lis"\x1b[D\t', "list/one.rs")
                check("next directory choice", b"\x1b[B\t", '@"list/other.rs"')
                check("symbolic link", b"\x15\x1b[200~alias.png\x1b[201~", "alias.png")
                check("truncated image", b"\x15\x1b[200~0.png broken.png\x1b[201~",
                      "Attach an image up to 2000")
                check("partial quote", b'\x1b[200~"0.png\x1b[201~', '"0.png')
                assert server.prompts == []
                for prompt in ["@xyz", "/model"]:
                    offset = len(terminal.output)
                    terminal.send(b"\x15" + prompt.encode() + b"\x1b\r")
                    terminal.wait_for(b"\x1b]7501;state=done:", offset=offset, visible=False)
                    terminal.wait_screen(f"Received input [{prompt}]")
                    check("submit " + prompt, b"", f"Received input [{prompt}]")
                first = next(m for m in reversed(server.tree_requests[0]) if m["role"] == "user")
                assert first["content"] == "@xyz", first
                drop = "\n".join(path.replace(" ", "\\ ") for path in images).encode()
                check("five files", b"\x1b[200~" + drop + b"\x1b[201~",
                      "Dropped images attached")
                # A batch exceeding the remaining count must leave all five
                # existing attachments and their order intact.
                check("overflow", b"\x1b[200~" + b"0.png " * 59 + b"\x1b[201~",
                      "Attach up to 63 images per prompt")
                offset = len(terminal.output)
                terminal.send(b"inspect\r")
                terminal.wait_for(b"\x1b]7501;state=done:", offset=offset, visible=False)
                terminal.wait_screen("Received input [inspect]")
                check("five sent", b"", "Received input [inspect]")
                assert server.prompts == ["@xyz", "/model", "inspect"], server.prompts
                user = next(m for m in reversed(server.tree_requests[-1]) if m["role"] == "user")
                assert user["content"] == [{"type": "text", "text": "inspect"}] + [
                    {"type": "image_url", "image_url": {
                        "url": f"data:image/{Path(path).suffix[1:]};base64," + base64.b64encode(data).decode()}}
                    for path, data in images.items()]
                # Select the first reply, then prove the exact branch was copied.
                def journals():
                    result = {}
                    for path in folder.rglob("*_*.jsonl"):
                        if not path.name.endswith(".progress.jsonl"):
                            entries = map(json.loads, path.read_bytes().splitlines())
                            result[path] = [row["id"] for row in entries if row.get("type") == "message"]
                    return result

                before = journals()
                [ids] = [entries for entries in before.values() if entries]
                assert len(ids) == 6, ids
                check("model before fork", b"/model alternate-model\r", "Model set to fixture/alternate-model")
                check("fork attachment", paste_image, "Dropped images attached")
                check("fork at entry", f"/fork {ids[1]}\r".encode(), "Cleared staged images on session switch.")
                assert "alternate-model" in screen(terminal.output, *terminal.size)[0][-1]
                after = journals()
                [child] = after.keys() - before.keys()
                assert after[child] == ids[:2], after
                assert all(after[path] == before[path] for path in before)
                [parent] = [p for p in before if before[p]]
                parent_id = json.loads(parent.read_bytes().splitlines()[0])["id"]
                terminal.send(paste_image)
                terminal.wait_screen("Dropped images attached")
                terminal.send(f"/resume {parent_id}\r".encode())
                terminal.wait_screen(f"Switched to session {parent_id}. Cleared staged images")
                # Verify the provider payload, not just the switch notice.
                offset = len(terminal.output)
                terminal.send(b"after switch\r")
                terminal.wait_for(b"\x1b]7501;state=done:", offset=offset, visible=False)
                terminal.wait_screen("Received input [after switch]")
                user = next(m for m in reversed(server.tree_requests[-1]) if m["role"] == "user")
                assert user["content"] == "after switch", user
                # Submit both lines in one write. A fast key reader must not
                # consume the old attachment while the fork is still opening.
                terminal.send(paste_image + b"/clone\rimmediate\r")
                terminal.wait_screen("Received input [immediate]")
                user = next(m for m in reversed(server.tree_requests[-1]) if m["role"] == "user")
                assert user["content"] == "immediate", user
                terminal.quit()


def compare_completion(host, frontend, server):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, server.server_port, version)
        env.pop("NO_COLOR", None)
        (root / "agent/.setup_done").touch()
        project = root / "project"
        (project / "list").mkdir()
        for name in ("list/one.rs", "list/other.rs", "中文示例.md"):
            (project / name).touch()
        verify_cell_logo(frontend, project, env)
        reference = {}
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        for label, command in [("native", native), ("extension", frontend)]:
            server.prompts.clear()
            with Terminal([*command, "--session-dir", root / label], project, env) as terminal:
                terminal.wait_screen("(fixture) parity-model")
                # Each sequence is one PTY write. Waiting for a popup before
                # sending Enter would conceal the editor publication race.
                for name, keys, marker in [
                    ("quick slash Enter", b"/mod\r", "Select model"),
                    ("quick path Enter", "\x03看下 @中文\r".encode(), "看下 @中文示例.md"),
                    ("selected mid-path", "\x15查 @中文x\x1b[D\x1b[B\r".encode(), "查 @中文示例.md"),
                    ("protected suffix", "\x15查 @中文x\x1b[D\t".encode(), "→ 中文示例.md"),
                    ("ordinary path popup", b"\x1b[F\x15./list/", "other.rs"),
                    ("bare path Tab", b"\x1b[B\t", "./list/one.rs"),
                    ("quick slash down", b"\x15/\x1b[B\t", "/clear"),
                    ("previous suggestion", b"\x15/\x1b[B\x1bp\t", "/help"),
                    ("next suggestion", b"\x15/\x1bn\t", "/clear"),
                    ("first file", b"\x15@list/\x1b[A\t", "@list/one.rs"),
                    ("last file", b"\x15@list/\x1b[B\x1b[B\t", "@list/other.rs"),
                    ("tools opened", b"\x15/tools\r", "[x] read"),
                    ("tools ignore text", b"re", "[x] read"),
                    ("tools toggle", b"\r", "[ ] read"),
                    ("image argument", b"\x03/images on\r", "Placeholder only"),
                    ("context argument", b"\x03/context skills\r", "Context — loaded resources"),
                    ("scope opened", b"\x03/scoped-models\r", "Enter toggles"),
                    ("scope add", b"alt\r", "alternate-model added"),
                    ("scope remove", b"\r", "alternate-model removed"),
                    ("hotkeys argument", b"\x03/hotkeys all\r", "Keyboard Shortcuts"),
                ]:
                    check_frame(reference, label, terminal, name, keys, marker)
                assert not server.prompts, server.prompts
                terminal.send(b"tree fixture normal prompt\r")
                terminal.wait_screen("Native branch response tree fixture normal prompt")
                assert server.prompts == ["tree fixture normal prompt"], server.prompts
                terminal.quit()
                # The hint must reference this frontend's actual saved journal.
                [journal] = [p for p in (root / label).rglob("*_*.jsonl")
                             if not p.name.endswith(".progress.jsonl")]
                session_id = journal.stem.rsplit("_", 1)[-1]
                assert len(session_id) == 36
                assert f"--session {session_id}".encode() in terminal.output
                assert b"Goodbye!" in terminal.output
            check_literal_input(command, project, env, server)


def check_literal_input(command, project, env, server):
    server.prompts.clear()
    server.echo_input = True
    try:
        with Terminal([*command, "--no-session"], project, env) as terminal:
            terminal.wait_screen("(fixture) parity-model")
            for selector in (b"/session 12345678-0000-0000-0000-000000000000", b"/resume " + b"x" * 36):
                terminal.send(selector + b"\r")
                terminal.wait_screen("Resume session")
                terminal.send(b"\x03")
                terminal.wait_screen("Esc abort")
            for key in (b"\x1b\r", b"\x1b[13;2u"):
                terminal.send(b"/model\r")
                terminal.wait_screen("Select model")
                offset = len(terminal.output)
                terminal.send(key)
                terminal.wait_for(b"Model set to fixture/parity-model", offset=offset)
            for text in ("/model", "/new", "/quit", "!printf safe-fixture", "!!printf safe-double"):
                before = len(terminal.output)
                terminal.send(text.encode() + b"\x1b\r")
                terminal.wait_screen(f"Received input [{text}]", timeout=10)
                terminal.wait_for(b"\x1b]7501;state=done:", offset=before, visible=False)
            server.finish_response.clear()
            terminal.send(b"\x1b[200~\n   padded input   \n\x1b[201~\r")
            terminal.wait_screen("Received input [padded input]")
            terminal.send(b"!printf queued-fixture\x1b\r")
            terminal.wait_screen("Follow-up: !printf queued-fixture")
            server.finish_response.set()
            terminal.wait_screen("Received input [!printf queued-fixture]")
            assert server.prompts == ["/model", "/new", "/quit", "!printf safe-fixture",
                                      "!!printf safe-double", "padded input", "!printf queued-fixture"], server.prompts
            terminal.quit()
            assert b"Goodbye!" in terminal.output
            print("PASS literal Alt+Enter, queued input, whitespace and quit")
    finally:
        server.finish_response.set()
        server.echo_input = False


def compare_long_tree(host, frontend, server):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        version = subprocess.check_output([host, "--version"], text=True).split()[-1]
        env = configure(root, server.server_port, version)
        (root / "agent/.setup_done").touch()
        project, seed = root / "project", root / "seed"
        native = [host, "--native-tui", "--tui-mode", "fullscreen"]
        # The native host owns this journal, including its sequence numbers.
        with Terminal([*native, "--session-dir", seed], project, env) as terminal:
            terminal.wait_for(b"(fixture) parity-model")
            for number in range(345):
                offset = len(terminal.output)
                terminal.send(f"tree fixture turn{number:03d}\r".encode())
                terminal.wait_for(b"\x1b]7501;state=done:", offset=offset, visible=False)
                server.tree_requests.clear()
            terminal.quit()
        [journal] = [p.relative_to(seed) for p in seed.rglob("*_*.jsonl")
                     if not p.name.endswith(".progress.jsonl")]
        for label, command in [("native", native), ("extension", frontend)]:
            dest = root / label
            shutil.copytree(seed, dest)
            with Terminal([*command, "--session-dir", dest, "--session", dest / journal], project, env) as terminal:
                terminal.wait_screen("Native branch response tree fixture turn344")
                terminal.send(b"/tree\r")
                terminal.wait_screen("Session tree")
                terminal.send(b"turn000")
                terminal.wait_screen("→ message #2 ")
                terminal.wait_screen("tree fixture turn000")
                terminal.send(b"\x15turn344")
                terminal.wait_screen("tree fixture turn344", after="Session tree")
                # Enter may arrive before the older pages. It must apply
                # to this query and never the current provisional row.
                terminal.send(b"\x15turn000\r")
                terminal.wait_screen("Moved to the selected session entry")
                terminal.send(b"tree fixture after rewind\r")
                terminal.wait_screen("Native branch response tree fixture after rewind")
                users = [m["content"] for m in server.tree_requests[-1] if m["role"] == "user"]
                assert users == ["tree fixture turn000", "tree fixture after rewind"], users
                terminal.quit()
            print("PASS", label, "tree search beyond the first window and branch selection")


def run_suite(host, frontend, suite, ask_user):
    # Each scenario owns its model gates. A failed dialog must not leave
    # another scenario waiting on the same request.
    model = {"tools": ToolModel, "live_tools": ToolModel, "retry": RetryModel,
             "tasks": TaskModel}.get(suite, Model)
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
            if suite == "host_alignment":
                compare_selectors(host, frontend, server, matching_host=True)
                compare_session_filter(host, frontend, server, matching_host=True)
                compare_turns(host, frontend, server, burst=True)
                compare_model_endpoints(host, frontend, server)
                compare_host_alignment(host, frontend, server)
            elif suite == "completion":
                compare_completion(host, frontend, server)
            elif suite == "long_tree":
                compare_long_tree(host, frontend, server)
            elif suite == "ask_user":
                compare_streaming(host, frontend, server, ask_user)
            elif suite == "durable":
                compare_durable(host, frontend, server.server_port)
            elif suite == "widgets":
                compare_widgets(host, frontend, server, ask_user)
            elif suite == "tasks":
                compare_tasks(host, frontend, server.server_port, ask_user)
            elif suite == "selection":
                compare_selection(host, frontend, server.server_port)
            elif suite == "clipboard":
                compare_clipboard(host, frontend, server)
            elif suite == "selectors":
                compare_selectors(host, frontend, server)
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
            elif suite == "session_filter":
                compare_session_filter(host, frontend, server)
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
            elif suite in ("live_tools", "retry"):
                compare_live(host, frontend, server, suite == "retry")
            elif suite == "tools":
                compare_tools(host, frontend, server.server_port)
                check_tidy(host, frontend, server)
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
    suites.add_argument("--shared", action="store_true",
                        help="compare shared screens and transitions on the post-migration host")
    suites.add_argument("--all", type=Path, metavar="ASK_USER_LIBRARY",
                        help="run the main comparisons, including dialogs with this ask_user library")
    suites.add_argument("--ask-user", type=Path,
                        help="real ask_user library for streaming, question and queue comparison")
    suites.add_argument("--completion", action="store_true",
                        help="check Apple Terminal, SSH, burst completion and selector interactions")
    suites.add_argument("--long-tree", action="store_true",
                        help="check cross-window filtering against a 690-row native tree")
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
    suites.add_argument("--session-filter", action="store_true",
                        help="check session picker filtering, focus and delivery beyond the first page")
    suites.add_argument("--startup", action="store_true",
                        help="compare the launch-time resume picker and selection")
    suites.add_argument("--history", action="store_true",
                        help="compare navigation through three native transcript pages")
    suites.add_argument("--notices", action="store_true",
                        help="compare release notes, resume and export notices on a matching host")
    suites.add_argument("--live-tools", action="store_true",
                        help="compare streamed tool cards before the calls execute")
    suites.add_argument("--retry", action="store_true",
                        help="compare provider backoff, countdown and successful recovery")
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
    suites.add_argument("--selection", action="store_true",
                        help="compare mouse selection, automatic copy and Ctrl+X retries")
    suites.add_argument("--clipboard", action="store_true",
                        help="compare OSC 52, fallback and multi-file image pastes")
    suites.add_argument("--selectors", action="store_true",
                        help="compare model filtering, resize, cycling and remapped dialog keys")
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
    suites.add_argument("--host-alignment", action="store_true",
                        help="compare completion, fork and negotiated multi-image input on a matching host")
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
    choices = ("default", "selectors", "completion", "long_tree", "clipboard", "turns", "footer", "shell", "durable", "ephemeral", "fork", "initial", "project", "themes", "settings", "regular", "narrow", "startup", "session_filter", "sessions", "history", "controls", "auth", "providers", "resources", "notices", "tools", "live_tools", "retry", "selection", "ask_user")
    if args.shared:
        selected = ("default", "narrow", "regular", "selectors", "turns", "long_tree", "session_filter", "live_tools", "retry", "selection")
    elif args.all:
        selected = choices
    else:
        flags = (*choices[1:], "host_alignment", "oauth", "widgets", "tasks")
        selected = [next((key for key in flags if getattr(args, key)), "default")]
    for suite in selected:
        run_suite(host, frontend, suite, args.all or args.ask_user or args.oauth or args.widgets or args.tasks)
