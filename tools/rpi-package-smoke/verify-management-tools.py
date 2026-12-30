"""Check service-only extensions, optional IM and automatic tracing against loopback fixtures."""
import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading

from stage_plugins import ext_for


def smoke(rpi, libraries):
    requests = []
    traced = threading.Event()

    class Fixture(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            if self.path == "/api/public/otel/v1/traces":
                if body.get("resourceSpans"):
                    traced.set()
                data, mime = b"{}", "application/json"
            elif self.path == "/v1/chat/completions":
                requests.append(body)
                choice = {"index": 0, "delta": {"role": "assistant", "content": "OK"}, "finish_reason": "stop"}
                data = ("data: " + json.dumps({"choices": [choice]}) + "\n\ndata: [DONE]\n\n").encode()
                mime = "text/event-stream"
            else:
                return self.send_error(404)
            self.send_response(200)
            self.send_header("Content-Type", mime)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    with tempfile.TemporaryDirectory(prefix="rpi-tools-") as tmp, ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        root = Path(tmp).resolve()
        url = f"http://127.0.0.1:{server.server_port}"
        agent = root / "agent"
        agent.mkdir()
        (agent / "models.json").write_text(json.dumps({"providers": {"fixture": {
            "api": "openai-completions", "baseUrl": url + "/v1", "apiKey": "fixture",
            "models": [{"id": "fixture", "name": "fixture", "contextWindow": 32768, "maxTokens": 128}]
        }}}), encoding="utf-8")
        env = {key: value for key, value in os.environ.items()
               if key.upper() in ("PATH", "SYSTEMROOT", "TEMP", "TMP", "TMPDIR")}
        env.update(HOME=str(root), USERPROFILE=str(root), RPI_CODING_AGENT_DIR=str(agent),
                   LANGFUSE_BASE_URL=url, LANGFUSE_PUBLIC_KEY="fixture", LANGFUSE_SECRET_KEY="fixture")
        command = [rpi, "--local-only", "--no-session", "--no-builtin-tools", "--provider", "fixture", "--model", "fixture"]
        prefix = "" if sys.platform == "win32" else "lib"
        for name in ("server", "im_message", "langfuse"):
            library = libraries / f"{prefix}rpi_{name}{ext_for(sys.platform)}"
            command += ["--extension", library.resolve(strict=True)]

        def check(switches, expected, *flags):
            requests.clear()
            traced.clear()
            subprocess.run([*command, *flags, "-p", "Reply OK"], cwd=root, env={**env, **switches},
                           stdout=subprocess.DEVNULL, check=True, timeout=30)
            assert len(requests) == 1, len(requests)
            tools = requests[0].get("tools", [])
            assert {t["function"]["name"] for t in tools} == expected, switches
            assert len(tools) == len(expected), switches
            assert traced.is_set(), f"automatic tracing missing for {switches}"
            size = len(json.dumps(tools, separators=(",", ":"), ensure_ascii=False).encode())
            print("PASS", switches, *flags, len(tools), "tools,", size, "bytes, automatic tracing active")

        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            check({}, set())
            # Former preview switches must never restore the removed tools.
            check({"RPI_SERVER_TOOLS": "1", "RPI_LANGFUSE_TOOLS": "1"}, set())
            check({"RPI_IM_MESSAGE_TOOLS": "true"}, set())
            check({"RPI_IM_MESSAGE_TOOLS": "1"}, {"im_message_server"})
            check({"RPI_IM_MESSAGE_TOOLS": "1"}, set(), "--exclude-tools", "im_message_server")
        finally:
            server.shutdown()
            thread.join(timeout=5)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rpi", type=Path, required=True)
    parser.add_argument("--libraries", type=Path, required=True)
    args = parser.parse_args()
    smoke(args.rpi.resolve(strict=True), args.libraries.resolve(strict=True))
