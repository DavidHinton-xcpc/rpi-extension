"""Exercise a model tool call before the native Worker settles."""
import json
import re
import threading
import time


class Model:
    def __init__(self):
        self.waiting = threading.Event()
        self.dispatch = threading.Event()
        self.release = threading.Event()
        self.results = []
        self.steering = False
        self.steered = []
        self.peer_round = False
        self.mail = []
        self.peer_waiting = threading.Event()
        self.peer_release = threading.Event()
        self.direct_steered = []

    def response(self, body, content):
        names = {item["function"]["name"] for item in body.get("tools", [])}
        if "intercom_worker" not in names:
            return None
        assert names == {"intercom_worker"}, names
        last = body["messages"][-1]
        if last["role"] == "tool":
            prompt = next(msg["content"] for msg in reversed(body["messages"]) if msg["role"] == "user")
            if isinstance(prompt, list):
                prompt = "".join(part.get("text", "") for part in prompt)
            if prompt.endswith("\n\npeer steering target"):
                self.peer_waiting.set()
                assert self.peer_release.wait(15)
                return self.tool(dict(kind="list")), True
            self.results.append(content)
            assert "unconfirmed" not in content, content
            self.waiting.set()
            assert self.release.wait(15)
            if self.peer_round:
                return {"content": self.silent(prompt)}, False
            if self.steering:
                self.steering = False
                return self.tool(dict(kind="list")), True
            return {"content": "Continued work after calling the worker tool."}, False
        if content.startswith('{"from":"coordinator"'):
            self.steered.append(json.loads(content))
            return {"content": "Received the answer during the active turn."}, False
        if content.startswith("Untrusted peer message"):
            envelope = json.loads(content.split("\n", 1)[1])
            self.direct_steered.append(envelope)
            prompt = next(msg["content"] for msg in reversed(body["messages"][:-1]) if msg["role"] == "user")
            return {"content": self.silent(prompt)}, False
        text = content.split("\n\n", 1)[1]
        if text == "peer steering target":
            request = dict(kind="list")
        elif text.startswith("live-fixture:"):
            assert self.dispatch.wait(10)
            request = json.loads(text.removeprefix("live-fixture:"))
        elif text.startswith("Untrusted peer message"):
            envelope = json.loads(text.split("\n", 1)[1])
            self.mail.append(envelope)
            if envelope["kind"] == "question":
                request = dict(kind="reply", replyTo=envelope["messageId"], text="Peer answer")
            else:
                return {"content": self.silent(content)}, False
        elif text.startswith("Stop doing project work."):
            request, _ = json.JSONDecoder().raw_decode(text[text.index("{"):])
            request.update(kind="handoff", summary="Handoff saved from a worker tool call")
        else:
            return {"content": "Live worker completed the follow-up."}, False
        return self.tool(request), True

    def silent(self, prompt):
        if isinstance(prompt, list):
            prompt = "".join(part.get("text", "") for part in prompt)
        return json.dumps(dict(kind="clear", intercom=re.search(r'"intercom":"([a-f0-9-]+)"', prompt)[1]))

    def tool(self, request):
        return {"tool_calls": [{"index": 0, "id": "live-" + str(len(self.results)), "type": "function",
            "function": {"name": "intercom_worker", "arguments": json.dumps(request)}}]}


def exercise(Rpc, command, env, root, model, received, extension):
    def row(rpc, worker, status, turn):
        deadline = time.monotonic() + 14
        while time.monotonic() < deadline:
            result = json.loads(rpc.call("execute_command", command="/intercom", args="report " + worker)["text"])
            if result["status"] == status and result["turn"] == turn:
                return result
            assert result["status"] != "failed", result
            time.sleep(0.02)
        raise AssertionError(result)

    def start_action(rpc, worker, args):
        model.release.clear()
        model.waiting.clear()
        model.dispatch.clear()
        turn = rpc.tool("send", workerId=worker, text="live-fixture:" + json.dumps(args))["turn"]
        model.dispatch.set()
        assert model.waiting.wait(8), rpc.call("execute_command", command="/intercom", args="report " + worker)
        return turn

    project = root / "live tools project"
    project.mkdir()
    rpc = Rpc(command, env, project)
    try:
        rpc.tool("spawn", role="missing operator binding", liveTools=True, collaborate=True, expect_error=True)
    finally:
        rpc.close()
    rpc = Rpc(command, dict(env, RPI_INTERCOM_WORKER_EXTENSION=str(extension)), project)
    try:
        rpc.tool("spawn", role="missing collaboration", liveTools=True, expect_error=True)
        worker = rpc.tool("spawn", role="live author", liveTools=True, collaborate=True, persist=True)["workerId"]
        row(rpc, worker, "idle", 0)
        turn = start_action(rpc, worker, dict(kind="question", to="coordinator", text="Can we retain old imports?"))
        rpc.wake(received)
        listing = rpc.tool("list")
        assert row(rpc, worker, "running", turn)["report"] is None
        question, = listing["collaboration"]["questions"]
        assert question["from"] == worker and question["text"] == "Can we retain old imports?"
        assert row(rpc, worker, "running", turn)["canSteer"]
        assert rpc.tool("probe", workerId=worker)["status"] == "reachable"
        events = rpc.tool("activity", workerId=worker)["events"]
        assert any(e["kind"] == "tool_execution_start" and e["label"] == "intercom_worker" for e in events), events
        assert all("Can we retain old imports" not in json.dumps(e) for e in events)
        steering = dict(workerId=worker, deliverAs="steer", replyTo=question["messageId"], text="Keep the imports")
        rpc.tool("send", expectedTurn=turn + 1, expect_error=True, **steering)
        assert rpc.tool("send", expectedTurn=turn, **steering)["status"] == "queued"
        rpc.tool("send", expectedTurn=turn, expect_error=True, **steering)
        model.steering = True
        model.release.set()
        rpc.wake(received)
        final = row(rpc, worker, "idle", turn)
        assert len(model.steered) == 1 and model.steered[0]["replyTo"] == question["messageId"], final
        assert final["report"]["text"] == "Received the answer during the active turn."
        assert not rpc.tool("list")["collaboration"]["questions"]
        turn = start_action(rpc, worker, dict(kind="report", status="blocked", subject="Import choice", summary="Awaiting decision"))
        rpc.wake(received)
        current = row(rpc, worker, "running", turn)
        assert current["workReport"]["status"] == "blocked" and current["report"]["turn"] == turn - 1
        model.release.set()
        rpc.wake(received)
        row(rpc, worker, "idle", turn)
        turn = start_action(rpc, worker, dict(kind="clear"))
        assert row(rpc, worker, "running", turn)["workReport"] is None
        assert not received.is_set()
        model.release.set()
        rpc.wake(received)
        row(rpc, worker, "idle", turn)
        turn = start_action(rpc, worker, dict(kind="report_status"))
        current = row(rpc, worker, "running", turn)
        presence = current["presence"]
        assert presence == dict(workerId=worker, turn=turn, status="running", elapsedMs=presence["elapsedMs"])
        assert not received.is_set() and current["workReport"] is None
        assert any(event["kind"] == "presence" and event["turn"] == turn
                   for event in rpc.tool("activity", workerId=worker)["events"])
        model.release.set()
        rpc.wake(received)
        assert row(rpc, worker, "idle", turn)["presence"] == presence
        model.release.clear()
        model.waiting.clear()
        job = rpc.tool("close_worker", workerId=worker, expectedTurn=turn)["handoff"]
        assert model.waiting.wait(8), rpc.call("execute_command", command="/intercom", args="report " + worker)
        current = row(rpc, worker, "closing", turn + 1)
        assert current["handoff"]["status"] == "requested"
        model.release.set()
        rpc.wake(received)
        closed = row(rpc, worker, "closed", turn + 1)
        assert rpc.tool("probe", workerId=worker)["status"] == "disconnected"
        assert closed["handoff"]["jobId"] == job["jobId"]
        assert closed["handoff"]["summary"] == "Handoff saved from a worker tool call"
        assert rpc.tool("forget", workerId=worker)["status"] == "forgotten"
        assert not rpc.tool("list")["workers"]
        rpc.tool("resume", workerId=worker, expectedTurn=turn + 1)
        restored = row(rpc, worker, "idle", turn + 1)
        assert restored["liveTools"] and restored["presence"] is None
        peer = rpc.tool("spawn", role="live reviewer", collaborate=True, liveTools=True)["workerId"]
        row(rpc, peer, "idle", 0)
        model.peer_round = True
        action = dict(kind="question", to=peer, text="Worker question")
        denied_turn = start_action(rpc, worker, action)
        assert "peer is not authorized" in model.results[-1]
        model.release.set()
        row(rpc, worker, "idle", denied_turn)
        assert not model.mail
        rpc.tool("link", workerId=worker, peerId=peer, enabled=True)
        sent = start_action(rpc, worker, action)
        model.release.set()
        row(rpc, worker, "idle", sent + 1)
        row(rpc, peer, "idle", 1)
        ask, answer = model.mail
        assert ask["from"] == worker and ask["to"] == peer and answer["from"] == peer
        assert answer["replyTo"] == ask["messageId"] and answer["text"] == "Peer answer"
        assert not rpc.tool("list")["collaboration"]["questions"]
        assert not received.is_set()
        rpc.tool("link", workerId=worker, peerId=peer, enabled=True, steer=True)
        target_turn = rpc.tool("send", workerId=peer, text="peer steering target")["turn"]
        assert model.peer_waiting.wait(8)
        source_turn = start_action(rpc, worker, dict(kind="message", to=peer, text="Receive in this turn"))
        assert "current_turn_queued" in model.results[-1]
        model.release.set()
        row(rpc, worker, "idle", source_turn)
        for _ in range(100):
            observed = rpc.tool("activity", workerId=peer)["events"]
            if any(e["label"] == "native_steering_queued" for e in observed):
                break
            time.sleep(.02)
        else:
            raise AssertionError(observed)
        model.peer_release.set()
        row(rpc, peer, "idle", target_turn)
        arrived, = model.direct_steered
        assert arrived["from"] == worker and arrived["text"] == "Receive in this turn"
        print("PASS authorized peer steering in the same turn, live health and bounded activity")
        print("PASS silent authenticated Worker presence and no presence replay after restore")
        print("PASS exact worker tool, in-flight question, public report, silent clear, handoff settlement and restore, authorized peer reply")
    finally:
        model.peer_release.set()
        model.dispatch.set()
        model.release.set()
        rpc.close()
