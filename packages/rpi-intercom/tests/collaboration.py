"""Native side of the shared collaboration scenarios. Runs inside native.smoke."""
import json
import re
import threading
import time
from pathlib import Path

CASE = json.loads(Path(__file__).with_name("matrix.json").read_text(encoding="utf-8"))


class CollaborationModel:
    def __init__(self):
        self.release = threading.Event()
        self.started = threading.Event()
        self.history = []
        self.mail = []
        self.closes = []
        self.close_mode = "normal"

    def answer(self, prompt, body):
        self.history.append(body)
        expected_tools = ["read"] if prompt.startswith("You are the matrix-reviewer ") else []
        assert sorted(t["function"]["name"] for t in body.get("tools", [])) == expected_tools
        header, task = prompt.split("\n\n", 1)
        if task.startswith("Stop doing project work."):
            job = re.search(r'"jobId":"([a-f0-9-]+)"', task)[1]
            self.closes.append(job)
            self.started.set()
            assert self.release.wait(12)
            return json.dumps(dict(jobId=job if self.close_mode == "normal" else "wrong", summary=CASE["handoff"]))
        token = re.search(r'"intercom":"([a-f0-9-]+)"', header)[1]
        if task == "busy":
            self.started.set()
            assert self.release.wait(12)
            action = dict(kind="clear")
        elif task.startswith("Untrusted peer message"):
            msg = json.loads(task.split("\n", 1)[1])
            self.mail.append(msg)
            if msg["kind"] == "question":
                action = dict(kind="reply", replyTo=msg["messageId"], text=CASE["answer"])
            else:
                action = dict(kind="clear")
        elif task == "verify reload":
            assert CASE["responsibility"] in header and "updated" in header
            assert CASE["question"] in json.dumps(body["messages"][:-1])
            action = dict(kind="clear")
        else:
            action = json.loads(task)
            if action.get("from") == "coordinator":
                self.mail.append(action)
                action = dict(kind="clear")
        return json.dumps(dict(intercom=token, **action))


def exercise(Rpc, command, env, root, model, received, reports):
    seen = {}
    rpc = Rpc(command, env, root)

    def row(worker, phase="idle", turn=None):
        deadline = time.monotonic() + 14
        while time.monotonic() < deadline:
            data = json.loads(rpc.call("execute_command", command="/intercom", args="report " + worker)["text"])
            if data["status"] == phase and (turn is None or data["turn"] == turn):
                return data
            if data["status"] == "failed":
                break
            time.sleep(0.03)
        raise AssertionError((phase, turn, data))

    def send(worker, **action):
        return rpc.tool("send", workerId=worker, text=json.dumps(action))["turn"]

    def pause():
        model.started.clear()
        model.release.clear()

    try:
        parent = rpc.call("get_state")["sessionId"]
        a, b = [rpc.tool("spawn", role="matrix-" + name, persist=True, collaborate=True, read=name == "reviewer")["workerId"]
                for name in ("author", "reviewer")]
        row(a)
        row(b)
        question = dict(kind="question", to=b, text=CASE["question"])
        send(a, **question)
        rpc.wake(received)
        seen["unconfiguredPeerRejected"] = "not authorized" in row(a)["report"]["text"] and not model.mail
        rpc.tool("link", workerId=a, peerId=a, enabled=True, expect_error=True)
        rpc.tool("link", workerId=a, peerId=b, enabled=True)
        rpc.tool("configure_worker", workerId=b, expectedRevision=0, responsibility="Verify results")
        pause()
        rpc.tool("send", workerId=b, text="busy")
        assert model.started.wait(10)
        rpc.tool("reload_worker", workerId=b, expectedRevision=1, expect_error=True)
        seen["busyReloadRejected"] = row(b, "running")["staged"]["revision"] == 1
        turn = send(a, **question)
        row(a, turn=turn)
        assert row(b, "running")["queued"] == 1 and not model.mail
        model.release.set()
        row(a, turn=turn + 1)
        first, answer = model.mail
        seen["busyRecipientGotQuestion"] = first["from"] == a and first["text"] == CASE["question"]
        seen["answerReturned"] = (answer["from"] == b and answer["replyTo"] == first["messageId"]
                                  and answer["text"] == CASE["answer"])
        assert not rpc.tool("list")["collaboration"]["questions"]
        rpc.tool("reload_worker", workerId=b, expectedRevision=1)
        # A revoked link stays revoked for queued deliveries after re-linking.
        pause()
        busy_turn = rpc.tool("send", workerId=b, text="busy")["turn"]
        assert model.started.wait(10)
        for _ in range(4):
            row(a, turn=send(a, **question))
        assert row(b, "running")["queued"] == 4
        full = send(a, **question)
        rpc.wake(received)
        assert "queue full" in row(a, turn=full)["report"]["text"]
        for enabled in (False, True):
            rpc.tool("link", workerId=a, peerId=b, enabled=enabled)
        model.release.set()
        assert row(b, turn=busy_turn)["queued"] == 0 and len(model.mail) == 2
        network = rpc.tool("list")["collaboration"]
        assert not network["questions"] and network["remainingPeerTurns"] == 10
        for i in range(10):
            row(a, turn=send(a, kind="message", to=b, text="ping"))
            row(b, turn=busy_turn+i+1)
        quota = send(a, kind="message", to=b, text="over budget")
        rpc.wake(received)
        assert "budget exhausted" in row(a, turn=quota)["report"]["text"]
        assert rpc.tool("list")["collaboration"]["remainingPeerTurns"] == 0
        print("PASS four queued peer turns, revocation across relink and bounded peer budget")
        send(a, kind="question", to="coordinator", text=CASE["question"])
        rpc.wake(received)
        seen["coordinatorGotQuestion"] = CASE["question"] in reports[-1]
        q, = rpc.tool("list")["collaboration"]["questions"]
        reply = dict(text=CASE["answer"], replyTo=q["messageId"])
        rpc.tool("send", workerId=b, expect_error=True, **reply)
        turn = rpc.tool("send", workerId=a, **reply)["turn"]
        row(a, turn=turn)
        assert model.mail[-1]["replyTo"] == q["messageId"]
        rpc.tool("send", workerId=a, expect_error=True, **reply)
        seen["reportedStatuses"] = []
        seen["subjectInNotification"] = False
        for status in CASE["statuses"]:
            turn = send(a, kind="report", subject=CASE["subject"], summary=CASE["summary"], status=status)
            rpc.wake(received)
            data = row(a, turn=turn)
            seen["reportedStatuses"].append(data["workReport"]["status"])
            seen["subjectInNotification"] |= CASE["subject"] in reports[-1]
            assert CASE["summary"] in reports[-1] and data["workReport"]["subject"] == CASE["subject"]
        remaining = rpc.tool("list")["remainingAutoReports"]
        turn = send(a, kind="clear")
        assert row(a, turn=turn)["workReport"] is None
        seen["clearNotified"] = rpc.tool("list")["remainingAutoReports"] != remaining
        n = len(model.history)
        update = dict(workerId=a, expectedRevision=0, role="matrix-updated", responsibility=CASE["responsibility"], timeoutSeconds=30)
        rpc.tool("configure_worker", expect_error=True, read=True, **update)
        rpc.tool("configure_worker", **update)
        rpc.tool("configure_worker", expect_error=True, **update)
        data = row(a)
        seen["stagedBeforeReload"] = data["staged"]["revision"] == 1 and data["profile"]["revision"] == 0
        rpc.tool("reload_worker", workerId=a, expectedRevision=2, expect_error=True)
        rpc.tool("reload_worker", workerId=a, expectedRevision=1)
        seen["passiveReload"] = len(model.history) == n and row(a)["profile"]["timeoutSeconds"] == 30
        turn = rpc.tool("send", workerId=a, text="verify reload")["turn"]
        row(a, turn=turn)
        pause()
        job = rpc.tool("close_worker", workerId=a, expectedTurn=turn)["handoff"]
        assert model.started.wait(10)
        rpc.tool("close_worker", workerId=a, expectedTurn=turn, expect_error=True)
        rpc.tool("send", workerId=a, text="reject", expect_error=True)
        seen["prematureClose"] = row(a, "closing")["handoff"]["status"] != "requested"
        model.release.set()
        rpc.wake(received)
        closed = row(a, "closed", turn+1)
        assert closed["handoff"]["jobId"] == job["jobId"] and closed["handoff"]["status"] == "closed"
        seen["duplicateClosedTwice"] = len(model.closes) != 1
        rpc.close()
        session, = (root / "sessions").rglob(f"*_{parent}.jsonl")
        rpc = Rpc(command + ["--session", session], env, root)
        n = len(model.history)
        rpc.tool("resume", workerId=a, expectedTurn=turn+1)
        restored = row(a, turn=turn+1)
        seen["handoffRetained"] = restored["handoff"]["summary"] == CASE["handoff"]
        seen["sameWorkerResumed"] = restored["workerId"] == a and len(model.history) == n
        assert restored["profile"]["revision"] == 1 and not rpc.tool("list")["collaboration"]["links"]
        assert seen == CASE["observations"], seen
        print("PASS native shared behavior matrix", json.dumps(seen, sort_keys=True))
        model.close_mode = "invalid"
        pause()
        rpc.tool("close_worker", workerId=a, expectedTurn=turn+1)
        assert model.started.wait(10)
        model.release.set()
        failed = row(a, "failed")
        assert failed["handoff"]["status"] == "uncertain" and "invalid handoff" in failed["report"]["text"]
        rpc.wake(received)
        rpc.tool("stop", workerId=a)
        rpc.tool("resume", workerId=a, expectedTurn=turn+2, expect_error=True)
        rpc.tool("resume", workerId=a, expectedTurn=turn+2, acknowledgeInterrupted=True)
        assert row(a)["handoff"]["status"] == "uncertain"
        assert len(model.closes) == 2
        model.close_mode = "normal"
        pause()
        timed = rpc.tool("close_worker", workerId=a, expectedTurn=turn+2, timeoutSeconds=1)
        assert model.started.wait(10)
        rpc.wake(received)
        uncertain = row(a, "failed")
        assert uncertain["handoff"]["status"] == "uncertain" and "timed out" in uncertain["report"]["text"]
        model.release.set()
        rpc.tool("stop", workerId=a)
        rpc.tool("resume", workerId=a, expectedTurn=turn+3, expect_error=True)
        rpc.tool("resume", workerId=a, expectedTurn=turn+3, acknowledgeInterrupted=True)
        assert row(a)["handoff"]["jobId"] == timed["handoff"]["jobId"]
        pause()
        stopped = rpc.tool("close_worker", workerId=a, expectedTurn=turn+3)
        assert model.started.wait(10)
        rpc.tool("stop", workerId=a)
        model.release.set()
        record = next(r for r in rpc.tool("list", saved=True)["saved"]["workers"] if r["workerId"] == a)
        assert record["interrupted"] and record["handoff"]["status"] == "uncertain"
        assert record["handoff"]["jobId"] == stopped["handoff"]["jobId"] and len(model.closes) == 4
        print("PASS wrong handoff ID, timeout, explicit cancellation, uncertainty and no replay")
    finally:
        model.release.set()
        rpc.close()
