"""Check OSC 7501 and double Escape across native, plugin and standalone PTYs."""

import argparse
import base64
from http.server import ThreadingHTTPServer
import json
from pathlib import Path
import select
import subprocess
import tempfile
import threading
import time

from pty_rpc import Model, Terminal, configure, fixture_png


QUERY = b"\x1b]7501;?\x1b\\"
STATUS = b"\x1b]7501;state="


def check_escape(terminal, server, case, png):
    def key(data):
        # A redraw can block on a full PTY. Drain its output while waiting
        # for the terminal to read this key, or Esc + draft becomes Alt+D.
        terminal.send(data)
        deadline = time.monotonic() + 5
        while select.select([terminal.slave], [], [], 0)[0]:
            terminal.receive(.005)
            assert time.monotonic() < deadline, ("unread terminal input", case)

    if case == "burst":
        # The pinned CI host can predate the Unix decoder fix. Exercise
        # each frontend directly, without comparing it to that host.
        terminal.send(b"\x1b\x1b")
        terminal.wait_screen("Session tree")
        terminal.send(b"\x1b\x1b[102;6u\x1b[200~draft.png\x1b[201~")
        terminal.wait_screen("Search: draft.png")
        key(b"\x1b")
        return

    if case == "image":
        terminal.send(b"\x1b[200~draft.png\x1b[201~")
        terminal.wait_screen("Dropped images attached")
    elif case == "spaces":
        terminal.send(b"  ")
    key(b"\x1b")
    # A cursor key or a type-and-delete sequence leaves the draft empty,
    # but must still disarm the first Esc. Ctrl+T takes the shortcut path.
    intervening = {"interrupted": b"\x03", "cursor": b"\x1b[D",
                   "edit": b"q\x7f", "shortcut": b"\x14"}
    if case in intervening:
        key(intervening[case])
    key(b"\x1b")
    if case == "empty":
        terminal.wait_screen("Session tree")
        key(b"\x1b")
        return

    # A tree opened by mistake would consume the next prompt as a filter.
    terminal.send(b"draft")
    if case == "spaces":
        # The editor has one cell of padding before the two original spaces.
        terminal.wait_screen("   draft", timeout=10)
    terminal.send(b"\r")
    terminal.wait_screen("Received input [draft]", timeout=10)
    terminal.wait_screen("↑20 ↓10", timeout=10)
    if case == "image":
        user = next(m for m in reversed(server.tree_requests[-1]) if m["role"] == "user")
        urls = [block["image_url"]["url"] for block in user["content"] if block["type"] == "image_url"]
        assert urls == ["data:image/png;base64," + base64.b64encode(png).decode()], urls


def check(command, server, version, root, rpi, pi, enabled, escape, *, console_reply=False):
    env = configure(root, server.server_port, version)
    env.pop("RPI_PROGRAM_STATUS")
    if rpi is not None:
        env["RPI_PROGRAM_STATUS"] = rpi
    if pi is not None:
        env["PI_PROGRAM_STATUS"] = pi
    env["SSH_TTY"] = "/dev/pts/fixture"
    (root / "agent/.setup_done").touch()
    png = fixture_png(1, side=4)
    (root / "project/draft.png").write_bytes(png)
    models = root / "agent/models.json"
    config = json.loads(models.read_text())
    config["providers"]["fixture"]["models"][0]["input"] = ["text", "image"]
    models.write_text(json.dumps(config))
    server.prompts.clear()
    with Terminal([*command, "--no-session"], root / "project", env) as terminal:
        if rpi == "auto":
            terminal.wait_for(QUERY, visible=False)
            if console_reply:
                # Replay a console that lost both ESC bytes and paused mid-reply.
                terminal.send(b"]7501;?:states=idle,working,")
                time.sleep(.25)
                terminal.send(b"done,blocked,error:kinds=permission,question,auth\\")
            else:
                time.sleep(.38)  # A slow client can reply after the original 150 ms window.
                terminal.send(b"\x1b]7501;?:states=idle,working,done\x1b\\")
        terminal.wait_for(b"(fixture) parity-model")
        terminal.send(b"probe\r")
        terminal.wait_screen("Received input [probe]")
        terminal.wait_screen("↑10 ↓5")
        assert server.prompts == ["probe"], server.prompts
        assert (QUERY in terminal.output) == (rpi == "auto"), (rpi, pi)
        if enabled:
            terminal.wait_for(STATUS + b"working:", visible=False)
            terminal.wait_for(STATUS + b"done:", visible=False)
        else:
            assert STATUS not in terminal.output, (rpi, pi)
        if escape:
            check_escape(terminal, server, escape, png)
        terminal.quit()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--frontends-only", action="store_true",
                        help="test the plugin and standalone frontend without the built-in TUI")
    for name in ("host", "tui", "extension"):
        parser.add_argument("--" + name, type=Path, required=True)
    args = parser.parse_args()
    host = args.host.resolve()
    version = subprocess.check_output([host, "--version"], text=True).split()[-1]
    frontends = {
        "native": [host, "--native-tui", "--tui-mode", "fullscreen"],
        "plugin": [host, "--extension", args.extension.resolve(), "--tui", "--tui-screen=fullscreen"],
        "standalone": [args.tui.resolve(), "--rpi", host, "--tui-mode", "fullscreen"],
    }
    if args.frontends_only:
        del frontends["native"]
    # Reuse a settled turn for each Escape check. Test both override names
    # and conflicting values, including explicit automatic discovery.
    cases = [(None, "0", False, "cursor"), (None, "1", True, "empty"),
             ("true", None, True, "spaces"), ("false", None, False, "image"),
             ("on", "0", True, "interrupted"), ("off", "1", False, "edit"),
             ("auto", "1", True, "shortcut"), ("1", None, True, "burst")]
    with ThreadingHTTPServer(("127.0.0.1", 0), Model) as server:
        server.prompts, server.tree_requests = [], []
        server.echo_input = True
        server.finish_response = threading.Event()
        server.finish_response.set()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            for label, command in frontends.items():
                if label != "native":  # Older compatibility hosts have their own filter.
                    with tempfile.TemporaryDirectory() as path:
                        check(command, server, version, Path(path).resolve(),
                              "auto", None, True, None, console_reply=True)
                    print("PASS", label, "split console reply without ESC bytes")
                for case in cases:
                    with tempfile.TemporaryDirectory() as path:
                        check(command, server, version, Path(path).resolve(), *case)
                print("PASS", label, f"{len(cases)} progress settings, {len(cases)} double Escape cases")
        finally:
            server.shutdown()


if __name__ == "__main__":
    main()
