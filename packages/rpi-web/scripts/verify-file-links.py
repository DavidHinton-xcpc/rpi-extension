"""Verify Web file-link prompt guidance with a real native host and loopback model.

Build rpi-web first, then run with explicit trusted --rpi and --extension paths.
All model traffic, profiles, transcripts and child processes are test-owned.
Does not install extensions, restart services or contact external model providers.
"""
import argparse
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import queue
import subprocess
import tempfile
import threading
import time

MARKER = "<rpi_web_file_links_v1>"
PROCESS_DIRECTORY = "Initial native project directory"
BASE = "FILE_LINK_FIXTURE_BASE"
EXTRA = "FILE_LINK_FIXTURE_EXISTING_APPEND"
QUESTION = "Reference a project file without using tools."


class Rpc:
    def __init__(self, command, env, cwd):
        self.events = queue.Queue()
        self.errors = []
        self.process = subprocess.Popen(command, cwd=cwd, env=env, stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                        text=True, encoding="utf-8")
        self.readers = [threading.Thread(target=self.read, daemon=True),
                        threading.Thread(target=lambda: self.errors.extend(self.process.stderr), daemon=True)]
        for reader in self.readers:
            reader.start()
        try:
            assert self.events.get(timeout=20)["type"] == "ready", self.errors
        except BaseException:
            self.close()
            raise

    def read(self):
        for line in self.process.stdout:
            try:
                self.events.put(json.loads(line))
            except ValueError:
                self.errors.append("non-JSON stdout: " + line)

    def prompt(self):
        self.process.stdin.write(json.dumps({"type": "prompt", "message": QUESTION}) + "\n")
        self.process.stdin.flush()
        while True:
            event = self.events.get(timeout=30)
            if event.get("type") == "response":
                assert event.get("success"), (event, self.errors)
            if event.get("type") == "agent_settled":
                assert event.get("outcome") == "completed", (event, self.errors)
                return

    def close(self):
        try:
            self.process.stdin.close()
            self.process.wait(timeout=10)
        finally:
            if self.process.poll() is None:
                self.process.kill()
                self.process.wait(timeout=5)
            for reader in self.readers:
                reader.join(timeout=5)
            self.process.stdout.close()
            self.process.stderr.close()


@contextmanager
def shared_broker(rpi, root, agent, env):
    broker = subprocess.Popen([str(rpi), "__rpi_local_host"], cwd=root, env=env,
                              stdin=subprocess.DEVNULL)
    try:
        socket_path = agent / "local-host-v1" / "rpc.sock"
        deadline = time.monotonic() + 10
        while not socket_path.is_socket():
            assert broker.poll() is None, f"test broker exited: {broker.returncode}"
            if time.monotonic() >= deadline:
                raise TimeoutError("test broker did not become ready")
            time.sleep(0.05)
        yield
    finally:
        if broker.poll() is None:
            broker.terminate()
            try:
                broker.wait(timeout=10)
            except subprocess.TimeoutExpired:
                broker.kill()
                broker.wait(timeout=5)


def check_prompt(rpi, extension, env, root, project, requests, mode, selected, turns, platform=None, hosted=False):
    project.mkdir(exist_ok=True)
    enabled = selected and platform is not None
    extra = EXTRA + (f"\n<{platform}>\n</{platform}>" if platform else "")
    (project / "instructions.md").write_text(BASE + "\n" + extra, encoding="utf-8")
    command = [str(rpi), "--mode", "rpc", "--approve", "--session-dir", str(root / mode)]
    if mode.startswith("legacy"):
        command += ["--local-only", "--extension", str(extension), "--no-builtin-tools",
                    "--no-skills", "--no-context-files", "--no-prompt-templates",
                    "--system-prompt", BASE, "--append-system-prompt", extra]
    else:
        selection = project / f"{mode}.json"
        selection.write_text(json.dumps({"version": 1, "instructions": ["instructions.md"],
            "skills": [], "extensions": [str(extension)] if selected else [],
            "tools": {"mode": "none"}}), encoding="utf-8")
        command += ["--resource-config", str(selection)]
    if hosted:
        command += ["--host"]
    rpc = Rpc(command, env, project)
    try:
        for _ in range(turns):
            before = len(requests)
            rpc.prompt()
            assert len(requests) == before + 1, "unexpected provider calls"
            messages = requests[-1]["messages"]
            system = "\n".join(str(m["content"]) for m in messages if m["role"] in ("system", "developer"))
            assert BASE in system and EXTRA in system, "lost existing instructions"
            assert system.count(MARKER) == int(enabled), (mode, "wrong guide count")
            assert PROCESS_DIRECTORY not in system, (mode, "prompt includes the process directory")
            if not mode.startswith("legacy"):
                assert f"Current working directory: {project}" in system.splitlines(), (mode, "wrong session directory")
            if enabled:
                assert system.index(BASE) < system.index(MARKER), "base must precede guide"
                assert "another Git worktree" in system
            user = [m["content"] for m in messages if m["role"] == "user"]
            assert user and all(content == QUESTION for content in user), "user text was rewritten"
    finally:
        rpc.close()
    assert rpc.process.returncode == 0, "".join(rpc.errors)
    print(f"PASS {mode}: original instructions and user text preserved; guide count={int(enabled)}")


def smoke(rpi, extension, shared_host):
    requests = []

    class Model(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            requests.append(json.loads(self.rfile.read(int(self.headers["Content-Length"]))))
            events = [
                {"choices": [{"index": 0, "delta": {"role": "assistant", "content": "Fixture complete."}, "finish_reason": None}]},
                {"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]},
            ]
            data = ("".join("data: " + json.dumps(event) + "\n\n" for event in events)
                    + "data: [DONE]\n\n").encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    server = ThreadingHTTPServer(("127.0.0.1", 0), Model)
    serving = threading.Thread(target=server.serve_forever, daemon=True)
    serving.start()
    try:
        with tempfile.TemporaryDirectory(prefix="rfl-") as directory:
            root = Path(directory).resolve()
            agent = root / "agent"
            project = root / "project with spaces"
            agent.mkdir()
            (agent / "models.json").write_text(json.dumps({"providers": {"fixture": {
                "api": "openai-completions", "baseUrl": f"http://127.0.0.1:{server.server_port}/v1",
                "apiKey": "loopback-fixture", "models": [{"id": "fixture", "name": "fixture",
                    "reasoning": False, "input": ["text"], "contextWindow": 32768, "maxTokens": 256}]
            }}}), encoding="utf-8")
            (agent / "settings.json").write_text(json.dumps({"defaultProvider": "fixture",
                "defaultModel": "fixture", "retry": {"enabled": False}}), encoding="utf-8")
            env = {key: value for key, value in os.environ.items()
                   if not key.endswith(("_API_KEY", "_AUTH_TOKEN", "_BASE_URL", "_PROXY"))
                   and not key.startswith("RPI_")}
            env.update(RPI_CODING_AGENT_DIR=str(agent), NO_PROXY="127.0.0.1,localhost")
            if shared_host:
                with shared_broker(rpi, root, agent, env):
                    for mode, workspace in [("shared-first", project), ("shared-second", root / "second project")]:
                        check_prompt(rpi, extension, env, root, workspace, requests, mode, True, 1, "rpi_web_presentation", hosted=True)
            else:
                for mode, selected, turns, platform in [
                    ("legacy-plain", True, 2, None),
                    ("legacy-web", True, 2, "rpi_web_presentation"),
                    ("legacy-desktop", True, 1, "rpi_work_desktop"),
                    ("exact-plain", True, 1, None),
                    ("exact-selected", True, 1, "rpi_work_desktop"),
                    ("exact-unselected", False, 1, "rpi_work_desktop"),
                ]:
                    check_prompt(rpi, extension, env, root, project, requests, mode, selected, turns, platform)
    finally:
        server.shutdown()
        server.server_close()
        serving.join(timeout=5)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rpi", type=Path, required=True)
    parser.add_argument("--extension", type=Path, required=True)
    parser.add_argument("--shared-host", action="store_true",
                        help="check two projects against one isolated native host on Unix")
    args = parser.parse_args()
    for path in (args.rpi, args.extension):
        if not path.is_absolute() or not path.is_file():
            parser.error("supply explicit absolute paths to existing trusted artifacts")
    smoke(args.rpi.resolve(), args.extension.resolve(), args.shared_host)
