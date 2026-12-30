"""Verify parent and child tool selection using the native CLI and a loopback model."""
import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading

from stage_plugins import ext_for

# Reuse the native RPC driver's timeouts, stream readers and child cleanup.
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "packages/rpi-intercom/tests"))
from native import Rpc


COORDINATOR = {"delegate_task", "subagent", "plan", "dispatch", "goal", "goal_complete", "goal_wait", "goal_blocked"}
SHARED = {"ask_user", "zoom", "search"}


def response(last, index):
    actions = {
        "ask": ("ask_user", {"question": "Fixture question"}),
        "cancel": ("ask_user", {"type": "confirm", "summary": "Fixture confirmation"}),
        "spawn": ("subagent", {"task": "print-worker"}),
        "delegate": ("delegate_task", {"task": "hosted-worker"}),
    }
    text = last["content"]
    if last["role"] == "user" and isinstance(text, str):
        action = actions.get("ask" if "hosted-worker" in text else text)
        if action:
            name, params = action
            return {"tool_calls": [{"index": 0, "id": f"call-{index}", "type": "function",
                                    "function": {"name": name, "arguments": json.dumps(params)}}]}, "tool_calls"
    return {"content": "fixture-result"}, "stop"


def verify_turn(rpc, mode, requests, parent):
    requests.clear()
    dialogs = 0
    assert rpc.call("prompt", message=mode)["accepted"]
    while True:
        event = rpc.next_event()
        if event["type"] == "ui_dialog_request":
            dialogs += 1
            assert rpc.call("ui_dialog_response", requestId=event["requestId"],
                            cancelled=mode == "cancel", answer={"text": "fixture-answer"})["accepted"]
        if event["type"] == "agent_settled":
            assert event["outcome"] == "completed", event
            break
    assert requests[0][0] == parent == requests[-1][0]
    assert dialogs == (0 if mode == "spawn" else 1)
    if mode in ("ask", "cancel"):
        assert ("cancel" if mode == "cancel" else "fixture-answer") in requests[-1][1]
    else:
        assert "fixture-result" in requests[-1][1]
        child = requests[1][0]
        assert "read" in child and not COORDINATOR.intersection(child)
        assert not any(name.startswith("intercom_") for name in child)
        if mode == "delegate":
            assert SHARED <= child and "fixture-answer" in requests[2][1]
        else:
            assert not child.intersection(SHARED)
    print(f"PASS {mode}, parent tools preserved")


def smoke(rpi, libraries):
    requests = []

    class Model(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            last = body["messages"][-1]
            requests.append(({t["function"]["name"] for t in body.get("tools", [])}, str(last["content"])))
            delta, finish = response(last, len(requests))
            chunks = [(dict(role="assistant"), None), (delta, None), ({}, finish)]
            events = [{"choices": [{"index": 0, "delta": d, "finish_reason": f}]} for d, f in chunks]
            data = ("".join("data: " + json.dumps(event) + "\n\n" for event in events) + "data: [DONE]\n\n").encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1", 0), Model) as server:
        root = Path(tmp).resolve()
        agent = root / "agent"
        extensions = agent / "extensions"
        extensions.mkdir(parents=True)
        (root / ".rpi/extensions").mkdir(parents=True)
        prefix = "" if sys.platform == "win32" else "lib"
        for name in ["ask_user", "goal", "orchestrator", "subagents", "optchat", "intercom"]:
            shutil.copy2(libraries / f"{prefix}rpi_{name}{ext_for(sys.platform)}", extensions)
        provider = {"api": "openai-completions", "baseUrl": f"http://127.0.0.1:{server.server_port}/v1",
                    "apiKey": "fixture", "models": [{"id": "fixture", "name": "fixture",
                                                      "contextWindow": 65536, "maxTokens": 1024}]}
        (agent / "models.json").write_text(json.dumps({"providers": {"fixture": provider}}), encoding="utf-8")
        (agent / "settings.json").write_text(json.dumps({"defaultProvider": "fixture", "defaultModel": "fixture",
                                                         "retry": {"enabled": False}}), encoding="utf-8")
        env = {k: v for k, v in os.environ.items() if k.upper() in ("PATH", "SYSTEMROOT", "TMPDIR", "TEMP", "TMP")}
        env.update(HOME=str(root), USERPROFILE=str(root), RPI_CODING_AGENT_DIR=str(agent),
                   RPI_OFFLINE="1", RPI_OPTCHAT_COMPACT="0")
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            for flags, expected in [(["-p"], False), (["--mode=json"], False), (["--tools", "ask_user", "-p"], True)]:
                requests.clear()
                subprocess.run([rpi, "--offline", "--no-session", *flags, "inventory"], cwd=root, env=env,
                               stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, check=True, timeout=30)
                assert len(requests) == 1 and ("ask_user" in requests[0][0]) == expected, flags
            rpc = Rpc([rpi, "--mode", "rpc", "--offline", "--approve", "--no-session"], env, root)
            try:
                assert "ask_user" in {x["name"] for x in rpc.call("get_commands")["commands"]}
                inventory = rpc.call("get_available_tools")
                parent = set(inventory.get("effectiveActiveTools", inventory["activeTools"]))
                assert COORDINATOR | SHARED | {"intercom_list"} <= parent
                for mode in ["ask", "cancel", "delegate", "spawn", "ask"]:
                    verify_turn(rpc, mode, requests, parent)
            finally:
                rpc.close()
        finally:
            server.shutdown()
            thread.join(timeout=5)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rpi", type=Path, required=True)
    parser.add_argument("--libraries", type=Path, required=True)
    args = parser.parse_args()
    smoke(args.rpi.resolve(strict=True), args.libraries.resolve(strict=True))
