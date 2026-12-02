"""Verify Web presentation and web-docs with real native sessions and a loopback model."""
import argparse
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import queue
import socket
import subprocess
import tempfile
import threading
import time
from urllib.error import URLError
from urllib.request import ProxyHandler, Request, build_opener

MARKER = "<rpi_web_presentation>"
BASE = "WEB_DOCS_EXISTING_PROJECT_INSTRUCTIONS"
QUESTION = "What does the Web presentation guide say?"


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


class Model(BaseHTTPRequestHandler):
    requests = []

    def log_message(self, *args):
        pass

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.requests.append(request)
        tools = {tool["function"]["name"] for tool in request.get("tools", [])}
        roles = [message["role"] for message in request["messages"]]
        delta = {"role": "assistant", "content": "Fixture complete."}
        finish = "stop"
        last_user = max(i for i, role in enumerate(roles) if role == "user")
        if "web-docs" in tools and "tool" not in roles[last_user + 1:]:
            delta = {"role": "assistant", "tool_calls": [{"index": 0, "id": f"call_web_docs_{len(self.requests)}",
                "type": "function", "function": {"name": "web-docs", "arguments": "{}"}}]}
            finish = "tool_calls"
        events = [
            {"choices": [{"index": 0, "delta": delta, "finish_reason": None}]},
            {"choices": [{"index": 0, "delta": {}, "finish_reason": finish}]},
        ]
        data = ("".join("data: " + json.dumps(event) + "\n\n" for event in events)
                + "data: [DONE]\n\n").encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


@contextmanager
def process(command, project, env, log_path):
    with log_path.open("w+") as log:
        child = subprocess.Popen(command, cwd=project, env=env, stdin=subprocess.DEVNULL,
                                 stdout=log, stderr=log)
        try:
            yield child
        except BaseException:
            log.seek(0)
            print(log.read())
            raise
        finally:
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(timeout=12)
                except subprocess.TimeoutExpired:
                    # Only this fixture's child is eligible for forced cleanup.
                    child.kill()
                    child.wait(timeout=5)


def wait_for(check, process):
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        assert process.poll() is None, f"test process exited: {process.returncode}"
        try:
            if check():
                return
        except (OSError, URLError):
            pass
        time.sleep(0.05)
    raise TimeoutError("test service did not become ready")


def assert_requests(start, enabled, calls, expect_prompt=True, project=None):
    has_prompt = enabled and expect_prompt
    requests = Model.requests[start:]
    assert len(requests) == calls, requests
    for request in requests:
        messages = request["messages"]
        system = "\n".join(m["content"] for m in messages if m["role"] in ("system", "developer"))
        assert BASE in system and system.count(MARKER) == int(has_prompt), system
        assert "<rpi_web_file_links_v1>" not in system, system
        if has_prompt:
            assert system.index(BASE) < system.index(MARKER)
            assert "![Experiment results]" in system and "Mermaid" in system
            assert json.dumps(str(project), ensure_ascii=False) in system, system
        users = [message["content"] for message in messages if message["role"] == "user"]
        assert users and all(user == QUESTION for user in users), users
        tools = {tool["function"]["name"] for tool in request.get("tools", [])}
        assert ("web-docs" in tools) is enabled, tools
    if enabled:
        result = [m["content"] for m in requests[-1]["messages"] if m["role"] == "tool"][-1]
        for example in ("[Setup](README.md)", "artifacts/chart.png", "`mermaid`", "downloads"):
            assert example in result, result


def web_case(rpi, web_command, env, project, root, expect_prompt, endpoint=None):
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    origin = f"http://127.0.0.1:{port}"
    config = root / "web.json"
    settings = dict(bind="127.0.0.1", port=port, project=str(project), rpiBin=str(rpi),
                    sessionDir=str(root / "sessions"), registry=str(root / "registry.json"))
    if endpoint:
        settings["localHostSocket"] = str(endpoint)
    config.write_text(json.dumps(settings), encoding="utf-8")
    command = [*web_command, str(config)]
    if command[-2] == "--webserver":
        command[-2:] = [f"--webserver={config}"]
    client = build_opener(ProxyHandler({}))

    def request(path, body=None):
        return client.open(Request(origin + "/api/v1" + path,
            data=None if body is None else json.dumps(body).encode(),
            headers={"X-RPI-Web": "1", "Origin": origin, "Content-Type": "application/json"}), timeout=25)

    def api(path, body=None):
        with request(path, body) as response:
            return json.load(response)

    def turn(session, enabled, calls):
        start = len(Model.requests)
        path = f"/sessions/{session}"
        snapshot = api(path + "/snapshot?includeHistory=false")
        with request(path + f"/events?after={snapshot['lastSeq']}") as stream:
            response = api(path + "/commands", {"type": "prompt", "message": QUESTION})
            assert response["success"] and response["data"]["accepted"], response
            for line in stream:
                if not line.startswith(b"data:"):
                    continue
                event = json.loads(line.split(b":", 1)[1])
                if event.get("type") == "agent_settled":
                    assert event["outcome"] == "completed", event
                    break
            else:
                raise AssertionError("session event stream closed before settlement")
        assert_requests(start, enabled, calls, expect_prompt, project)

    with process(command, project, env, root / "web.log") as server:
        wait_for(lambda: api("/health")["ok"], server)
        session = api("/sessions", {})["sessionId"]
        turn(session, True, 2)
        fork = api(f"/sessions/{session}/fork", {})["sessionId"]
        turn(fork, True, 2)
        exact = api("/sessions", {"resources": {"version": 1, "instructions": ["AGENTS.md"],
                     "tools": {"mode": "none"}}})["sessionId"]
        turn(exact, False, 1)
    with process(command, project, env, root / "reopen.log") as server:
        wait_for(lambda: api("/health")["ok"], server)
        reopened = api(f"/sessions/{session}/open", {})
        assert reopened["sessionId"] == session and reopened["status"] == "ready", reopened
        turn(session, True, 2)


def smoke(rpi, web, extension, expect_prompt):
    server = ThreadingHTTPServer(("127.0.0.1", 0), Model)
    serving = threading.Thread(target=server.serve_forever, daemon=True)
    serving.start()
    try:
        with tempfile.TemporaryDirectory(prefix="wd-") as directory:
            root = Path(directory).resolve()
            agent = root / "a"
            project = root / "project with spaces"
            agent.mkdir()
            project.mkdir()
            (project / "AGENTS.md").write_text(BASE, encoding="utf-8")
            (agent / "models.json").write_text(json.dumps({"providers": {"fixture": {
                "api": "openai-completions", "baseUrl": f"http://127.0.0.1:{server.server_port}/v1",
                "apiKey": "loopback-fixture", "models": [{"id": "fixture", "name": "fixture",
                    "reasoning": False, "input": ["text"], "contextWindow": 32768, "maxTokens": 256}]
            }}}), encoding="utf-8")
            (agent / "settings.json").write_text(json.dumps({"defaultProvider": "fixture",
                "defaultModel": "fixture", "retry": {"enabled": False}}), encoding="utf-8")
            env = {key: value for key, value in os.environ.items()
                   if not key.endswith(("_API_KEY", "_AUTH_TOKEN", "_BASE_URL", "_PROXY"))
                   and not key.startswith(("RPI_", "XDG_"))}
            env.update(HOME=str(root), RPI_CODING_AGENT_DIR=str(agent), NO_PROXY="127.0.0.1,localhost")

            standalone = root / "standalone"
            standalone.mkdir()
            web_case(rpi, [web, "--config"], env, project, standalone, expect_prompt)
            print("PASS standalone Web: model tool calls, fork, reopen, and exact selection")

            if os.name == "posix":
                shared = root / "shared"
                shared.mkdir()
                endpoint = agent / "local-host-v1/area-t/rpc.sock"
                with process([rpi, "__rpi_local_host", "t"], project, env, root / "host.log") as host:
                    wait_for(endpoint.exists, host)
                    web_case(rpi, [rpi, "--local-only", "--extension", extension, "--webserver"],
                             env, project, shared, expect_prompt, endpoint)
                print("PASS Web extension with Local Host socket: same session behavior")

            start = len(Model.requests)
            rpc = Rpc([rpi, "--mode", "rpc", "--approve", "--local-only", "--extension", extension,
                       "--no-session"], env, project)
            try:
                rpc.prompt()
                assert_requests(start, False, 1)
            finally:
                rpc.close()
            assert rpc.process.returncode == 0, "".join(rpc.errors)
            print("PASS an independent native RPC session can load rpi-web without Web tools or prompt text")
    finally:
        server.shutdown()
        server.server_close()
        serving.join(timeout=5)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("rpi", "web", "extension"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--legacy-host", action="store_true",
                        help="Require working tools and absence of the newer system-prompt contribution")
    args = parser.parse_args()
    paths = (args.rpi, args.web, args.extension)
    if any(not path.is_absolute() or not path.is_file() for path in paths):
        parser.error("supply explicit absolute paths to existing trusted artifacts")
    smoke(*(path.resolve() for path in paths), expect_prompt=not args.legacy_host)
