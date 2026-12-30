"""Run intercom in the real RPC host against a loopback model with a private profile."""
import argparse
import collaboration
import coordination
import live_tools
import shared
import herdr_live
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import queue
import subprocess
import sys
import tempfile
import teams
import threading
import time


class Rpc:
    def __init__(self, command, env, cwd):
        self.output = queue.Queue()
        self.errors = []
        self.process = subprocess.Popen(command, env=env, cwd=cwd, stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                        text=True, encoding="utf-8")
        self.readers = [threading.Thread(target=self.read, daemon=True), threading.Thread(
            target=lambda: self.errors.extend(self.process.stderr), daemon=True)]
        for reader in self.readers:
            reader.start()
        try:
            assert self.output.get(timeout=20)["type"] == "ready"
        except BaseException:
            self.close(check=False)
            raise
        self.next_id = 0

    def read(self):
        for line in self.process.stdout:
            self.output.put(json.loads(line))

    def call(self, kind, **params):
        self.next_id += 1
        key = str(self.next_id)
        self.process.stdin.write(json.dumps(dict(type=kind, id=key, **params)) + "\n")
        self.process.stdin.flush()
        while True:
            event = self.next_event()
            if event.get("type") == "response" and event.get("id") == key:
                assert event["success"], event
                return event["data"]

    def tool(self, tool_name, expect_error=False, **params):
        request = {"name": "intercom_" + tool_name, "params": params}
        assert self.call("prompt", message="fixture:" + json.dumps(request))["accepted"]
        results = []
        while True:
            event = self.next_event()
            if event["type"] == "tool_execution_end":
                assert event["toolName"] == request["name"], event
                assert event["isError"] == expect_error, event
                results.append(event["result"])
            if event["type"] == "agent_settled":
                assert len(results) == 1, (event, results)
                return results[0] if expect_error else results[0]["details"]

    def next_event(self):
        try:
            return self.output.get(timeout=12)
        except queue.Empty as error:
            raise AssertionError((self.process.poll(), self.errors)) from error

    def wake(self, received):
        # An extension-driven turn need not emit an RPC prompt settlement.
        assert received.wait(10), self.errors
        received.clear()
        for _ in range(100):
            history = self.call("get_messages", limit=4)
            if "Report received." in json.dumps(history["messages"][-1]) and not self.call("get_state").get("activeOperation"):
                return
            time.sleep(0.02)
        raise AssertionError("coordinator did not commit the automatic turn")

    def close(self, check=True):
        try:
            self.process.stdin.close()
            self.process.wait(timeout=15)
        finally:
            if self.process.poll() is None:
                self.process.kill()
                self.process.wait(timeout=5)
            for reader in self.readers:
                reader.join(timeout=5)
            self.process.stdout.close()
            self.process.stderr.close()
        if check:
            assert self.process.returncode == 0, "".join(self.errors)


def assert_check_tools(request, enabled):
    # Check the actual provider payload across native RPC versions.
    tools = {t["function"]["name"]: t["function"] for t in request["tools"]}
    assert ("intercom_check" in tools) == enabled, sorted(tools)
    fields = tools["intercom_integrate"]["parameters"]["properties"]
    assert ("check" in fields) == enabled, sorted(fields)


def worktree_smoke(command, env, root, received, release, writer_results, requests):
    repo = root / "fixture repo"
    repo.mkdir()
    def git(*args, cwd=repo):
        return subprocess.check_output(["git", "-c", "core.hooksPath=/dev/null", *args],
                                       cwd=cwd, env=env, timeout=10, text=True).strip()

    git("init", "-q")
    original = repo / "main.txt"
    original.write_text("committed\n")
    (repo / "locked.txt").write_text("unchanged\n")
    (repo / ".gitignore").write_text("ignored.txt\n")
    (repo / "linked").symlink_to(repo)
    def check(name, *args, timeout=10):
        return dict(name=name, program=sys.executable, args=["-I", *args], timeoutSeconds=timeout)

    (repo / "test_fixture.py").write_text('''import os, unittest
from pathlib import Path
class Fixture(unittest.TestCase):
    def test_worktree(self):
        self.assertEqual(Path("main.txt").read_text(), "reviewed\\n")
        self.assertEqual(Path("new/result.txt").read_text(), "new file\\n")
        self.assertFalse(Path("draft.txt").exists())
        self.assertNotIn("INTERCOM_PRIVATE_TEST", os.environ)
        self.assertNotIn("RPI_INTERCOM_CHECKS", os.environ)
''')
    (repo / "sleep_fixture.py").write_text('''import os, subprocess, sys, time
from pathlib import Path
child = subprocess.Popen([sys.executable, "-I", "-c", "import time; time.sleep(60)"])
Path(sys.argv[1]).write_text(f"{os.getpid()} {child.pid}")
print("started", flush=True)
time.sleep(60)
''')
    definitions = [
        check("build", "-m", "py_compile", "test_fixture.py"),
        check("test", "-m", "unittest", "discover", "-s", ".", "-p", "test_fixture.py"),
        check("rewrite", "-c", "from pathlib import Path; Path('main.txt').write_text('changed by check')"),
        check("fail", "-c", "import sys; print('bad test', file=sys.stderr); sys.exit(7)"),
        check("slow", "sleep_fixture.py", "timeout.pids", timeout=1),
        check("cancel", "sleep_fixture.py", "cancel.pids", timeout=30),
    ]
    env = dict(env, RPI_INTERCOM_CHECKS=json.dumps(dict(project=str(repo), checks=definitions)),
               INTERCOM_PRIVATE_TEST="not-for-checks")
    git("add", ".")
    git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
        "-c", "commit.gpgsign=false", "commit", "-qm", "base")
    base = git("rev-parse", "HEAD")
    original.write_text("parent draft\n")
    (repo / "draft.txt").write_text("local only\n")
    paths = ["main.txt", "new/result.txt", "linked/main.txt", "ignored.txt"]
    rpc = Rpc(command + ["--no-builtin-tools"], env, repo)
    try:
        rpc.tool("spawn", role="writer", writePaths=paths, expect_error=True)
    finally:
        rpc.close()

    def status(rpc, worker):
        for _ in range(300):
            row = json.loads(rpc.call("execute_command", command="/intercom", args="report " + worker)["text"])
            if row["status"] not in ("starting", "restoring"):
                return row
            time.sleep(0.02)
        raise AssertionError(row)

    rpc = Rpc(command, env, repo)
    try:
        parent = rpc.call("get_state")["sessionId"]
        rpc.tool("spawn", role="writer", writePaths=["../escape"], expect_error=True)
        assert_check_tools(requests[-1], True)
        rpc.tool("spawn", role="writer", writePaths=[".git/config"], expect_error=True)
        created = rpc.tool("spawn", role="writer", writePaths=paths, persist=True)
        worker = created["workerId"]
        checkout = Path(created["worktree"])
        row = status(rpc, worker)
        assert row["status"] == "idle" and row["base"] == base, row
        assert not (checkout / "draft.txt").exists() and (checkout / "main.txt").read_text() == "committed\n"
        # Make the loopback model call the actual read/edit/write tools in the child.
        for name, args in [
                ("read", dict(path="main.txt")),
                ("edit", dict(path="main.txt", edits=[dict(oldText="committed", newText="reviewed")])),
                ("write", dict(path="new/result.txt", content="new file\n")),
                ("write", dict(path="locked.txt", content="forbidden")),
                ("write", dict(path="linked/main.txt", content="forbidden")),
                ("write", dict(path=str(original), content="forbidden")),
                ("write", dict(path="ignored.txt", content="inspect me"))]:
            release.clear()
            request = json.dumps(dict(name=name, params=args))
            rpc.tool("send", workerId=worker, text="writer-fixture:" + request)
            release.set()
            rpc.wake(received)
        assert len(writer_results) == 7, writer_results
        assert "committed" in writer_results[0], writer_results
        assert (checkout / "main.txt").read_text() == "reviewed\n", writer_results
        assert (checkout / "new/result.txt").read_text() == "new file\n", writer_results
        assert (checkout / "locked.txt").read_text() == "unchanged\n"
        assert original.read_text() == "parent draft\n"
        changes = rpc.tool("changes", workerId=worker)
        assert changes["ignored"] == ["ignored.txt"], changes
        rpc.tool("changes", workerId=worker, path="ignored.txt", expect_error=True)
        files = changes["files"]
        assert {f["path"] for f in files} == {"main.txt", "new/result.txt"}, files
        assert "+reviewed" in rpc.tool("changes", workerId=worker, path="main.txt")["patch"]
        assert "+new file" in rpc.tool("changes", workerId=worker, path="new/result.txt")["patch"]
        rpc.tool("changes", workerId=worker, path="locked.txt", expect_error=True)
        available = rpc.tool("list")["checks"]["available"]
        assert [c["name"] for c in available] == [c["name"] for c in definitions]
        params = dict(workerId=worker, expectedTurn=7)
        rpc.tool("check", expect_error=True, name="unknown", **params)
        rpc.tool("check", expect_error=True, name="test", workerId=worker, expectedTurn=6)
        rpc.tool("check", expect_error=True, name="test", args=["ignored"], **params)
        # A symlink in writePaths must prevent execution, even when the check
        # itself would only touch a different file.
        rpc.tool("check", name="rewrite", expect_error=True, **params)
        assert (checkout / "main.txt").read_text() == "reviewed\n"
        (checkout / "linked").unlink()
        build = rpc.tool("check", name="build", **params)
        assert build["passed"] and build["exitCode"] == 0 and build["base"] == base, build
        assert list((checkout / "__pycache__").glob("*.pyc")) and not (repo / "__pycache__").exists()
        tests = rpc.tool("check", name="test", **params)
        assert tests["passed"] and "Ran 1 test" in tests["stderr"]["text"], tests
        rewritten = rpc.tool("check", name="rewrite", **params)
        assert rewritten["exitCode"] == 0 and not rewritten["passed"], rewritten
        assert rewritten["status"] == status(rpc, worker)["lastCheck"]["status"] == "inputs_changed"
        assert (checkout / "main.txt").read_text() == "changed by check"
        assert original.read_text() == "parent draft\n"
        (checkout / "main.txt").write_text("reviewed\n")
        failure = rpc.tool("check", name="fail", **params)
        assert failure["status"] == "failed" and failure["exitCode"] == 7 and not failure["passed"], failure
        assert "bad test" in failure["stderr"]["text"]
        timeout = rpc.tool("check", name="slow", **params)
        assert timeout["status"] == "timeout" and not timeout["passed"] and timeout["exitCode"] is None, timeout
        assert "started" in timeout["stdout"]["text"]
        assert status(rpc, worker)["lastCheck"]["status"] == "timeout"

        def reaped(marker):
            pids = [int(n) for n in (checkout / marker).read_text().split()]
            for pid in pids:
                for _ in range(100):
                    try:
                        os.kill(pid, 0)
                    except ProcessLookupError:
                        break
                    time.sleep(0.02)
                else:
                    raise AssertionError(f"surviving check process {pid}")

        reaped("timeout.pids")
        request = {"name":"intercom_check", "params":dict(params, name="cancel")}
        assert rpc.call("prompt", message="fixture:" + json.dumps(request))["accepted"]
        for _ in range(200):
            if (checkout / "cancel.pids").exists():
                break
            time.sleep(0.025)
        assert status(rpc, worker)["status"] == "checking"
        rpc.call("abort")
        reaped("cancel.pids")
        assert status(rpc, worker)["status"] == "idle"
        git("restore", "--", "linked", cwd=checkout)
        print("PASS configured build, unit test, input drift, rejected override, failure, timeout and abort with group cleanup")
    finally:
        release.set()
        rpc.close()
    saved = next((root / "sessions").rglob(f"*_{parent}.jsonl"))
    resume = command + ["--session", str(saved)]
    rpc = Rpc(resume, env, repo)
    try:
        rpc.tool("resume", workerId=worker, expectedTurn=7)
        row = status(rpc, worker)
        assert row["status"] == "idle" and Path(row["worktree"]) == checkout, row
        assert row["lastCheck"] is None
        assert len(rpc.tool("changes", workerId=worker)["files"]) == 2
        # Compose two worker outputs only after preview and digest validation.
        second = rpc.tool("spawn", role="coauthor", writePaths=["new/result.txt", "main.txt"])
        coauthor = second["workerId"]
        second_root = Path(second["worktree"])
        assert status(rpc, coauthor)["status"] == "idle"
        for path, text in [("new/result.txt", "new file\n"), ("main.txt", "different version\n")]:
            release.clear()
            request = json.dumps(dict(name="write", params=dict(path=path, content=text)))
            rpc.tool("send", workerId=coauthor, text="writer-fixture:" + request)
            release.set()
            rpc.wake(received)
        def sources(left, right):
            return [dict(workerId=worker, expectedTurn=7, paths=left),
                    dict(workerId=coauthor, expectedTurn=2, paths=right)]
        rpc.tool("integrate", expect_error=True, sources=sources(["locked.txt"], ["new/result.txt"]))
        rpc.tool("integrate", expect_error=True, sources=sources(["main.txt"], ["unlisted.txt"]))
        conflict = rpc.tool("integrate", sources=sources(["main.txt"], ["main.txt"]))
        assert conflict["status"] == "conflict" and conflict["conflicts"] == ["main.txt"], conflict
        assert "destination" not in conflict
        selected = sources(["main.txt"], ["new/result.txt"])
        preview = rpc.tool("integrate", sources=selected)
        candidate = Path(preview["destination"])
        assert preview["status"] == "preview" and not candidate.exists(), preview
        output = second_root / "new/result.txt"
        output.write_text("modified after preview\n")
        rpc.tool("integrate", sources=selected, expectedDigest=preview["digest"], expect_error=True)
        assert not candidate.exists()
        output.write_text("new file\n")
        merged = rpc.tool("integrate", sources=selected, expectedDigest=preview["digest"], check="test")
        assert merged["status"] == "created" and merged["check"]["passed"], merged
        assert candidate != checkout and candidate != second_root
        assert (candidate / "main.txt").read_text() == "reviewed\n"
        assert (candidate / "new/result.txt").read_text() == "new file\n"
        assert not (candidate / "ignored.txt").exists()
        assert (second_root / "main.txt").read_text() == "different version\n"
        assert original.read_text() == "parent draft\n"
        rpc.tool("integrate", sources=selected, expectedDigest=preview["digest"], expect_error=True)
        same_edits = sources(["main.txt", "new/result.txt"], ["new/result.txt"])
        preview = rpc.tool("integrate", sources=same_edits)
        assert preview["status"] == "preview" and not preview["conflicts"], preview
        changed = rpc.tool("integrate", sources=same_edits, expectedDigest=preview["digest"], check="rewrite")
        assert changed["check"]["exitCode"] == 0 and not changed["check"]["passed"], changed
        assert changed["check"]["status"] == "inputs_changed" and original.read_text() == "parent draft\n"
        assert status(rpc, worker)["status"] == status(rpc, coauthor)["status"] == "idle"
        print("PASS two-worker preview, conflict, stale digest, separate candidate, verification and no overwrite")
    finally:
        rpc.close()
    git("switch", "-qc", "unrelated", cwd=checkout)
    rpc = Rpc(resume, env, repo)
    try:
        rpc.tool("resume", workerId=worker, expectedTurn=7)
        row = status(rpc, worker)
        assert row["status"] == "failed" and "branch" in row["report"]["text"], row
    finally:
        rpc.close()
    assert original.read_text() == "parent draft\n" and git("rev-parse", "HEAD") == base
    print("PASS worktree edit/write, scope denial, parent drafts, review, restore and branch guard")


def recovery_smoke(command, env, root, workers, received, release, started):
    def status(rpc, worker):
        for _ in range(200):
            result = rpc.call("execute_command", command="/intercom", args="report " + worker)
            row = json.loads(result["text"])
            if row["status"] not in ("starting", "restoring"):
                return row
            time.sleep(0.025)
        raise AssertionError(row)

    rpc = Rpc(command, env, root)
    try:
        parent = rpc.call("get_state")["sessionId"]
        worker = rpc.tool("spawn", role="historian", persist=True, read=True)["workerId"]
        release.clear()
        rpc.tool("send", workerId=worker, text="remember this exact sentence")
        release.set()
        rpc.wake(received)
        report = rpc.tool("report", workerId=worker)["report"]
        assert report["ok"], report
        assert rpc.tool("list", saved=True)["saved"]["workers"][0]["turn"] == 1
        rpc.tool("resume", workerId=worker, expectedTurn=1, expect_error=True)
    finally:
        rpc.close()

    files = list((root / "sessions").rglob(f"*_{parent}.jsonl"))
    assert len(files) == 1, files
    resume = command + ["--session", str(files[0])]
    # A different session in the same directory cannot discover or open this worker.
    rpc = Rpc(command, env, root)
    try:
        assert not rpc.tool("list", saved=True)["saved"]["workers"]
        rpc.tool("resume", workerId=worker, expectedTurn=1, expect_error=True)
    finally:
        rpc.close()
    rpc = Rpc(resume + ["--no-builtin-tools"], env, root)
    try:
        rpc.tool("resume", workerId=worker, expectedTurn=1, expect_error=True)
    finally:
        rpc.close()
    rpc = Rpc(resume, env, root)
    try:
        saved = json.loads(rpc.call("execute_command", command="/intercom", args="saved")["text"])
        assert saved["workers"][0]["workerId"] == worker, saved
        rpc.tool("resume", workerId=worker, expectedTurn=0, expect_error=True)
        before = len(workers)
        rpc.tool("resume", workerId=worker, expectedTurn=1)
        row = status(rpc, worker)
        assert row["status"] == "idle" and row["report"] == report, row
        assert len(workers) == before and not received.is_set()
        release.clear()
        assert rpc.tool("send", workerId=worker, text="continue after restart")["turn"] == 2
        release.set()
        rpc.wake(received)
        messages = json.dumps(workers[-1]["messages"])
        assert "remember this exact sentence" in messages and report["text"] in messages, messages
        assert [t["function"]["name"] for t in workers[-1]["tools"]] == ["read"]
        release.clear()
        started.clear()
        rpc.tool("send", workerId=worker, text="interrupted work")
        assert started.wait(5)
        rpc.tool("stop", workerId=worker)
    finally:
        rpc.close()
        release.set()
    rpc = Rpc(resume, env, root)
    try:
        saved = rpc.tool("list", saved=True)["saved"]["workers"][0]
        assert saved["interrupted"] and saved["turn"] == 3, saved
        rpc.tool("resume", workerId=worker, expectedTurn=3, expect_error=True)
        before = len(workers)
        rpc.tool("resume", workerId=worker, expectedTurn=3, acknowledgeInterrupted=True)
        row = status(rpc, worker)
        assert row["status"] == "idle" and row["turn"] == 3, row
        assert before == len(workers) and not received.is_set()
        release.clear()
        assert rpc.tool("send", workerId=worker, text="new request only")["turn"] == 4
        release.set()
        rpc.wake(received)
        assert before + 1 == len(workers)
        assert not rpc.tool("list", saved=True)["saved"]["workers"][0]["interrupted"]
        rpc.tool("stop", workerId=worker)
    finally:
        rpc.close()
        release.set()
    # Kill only the test-owned coordinator while a child is still at the provider.
    rpc = Rpc(resume, env, root)
    try:
        rpc.tool("resume", workerId=worker, expectedTurn=4)
        assert status(rpc, worker)["status"] == "idle"
        release.clear()
        started.clear()
        rpc.tool("send", workerId=worker, text="crash fixture")
        assert started.wait(5)
        rpc.process.kill()
    finally:
        rpc.close(check=False)
        release.set()
    rpc = Rpc(resume, env, root)
    try:
        saved = rpc.tool("list", saved=True)["saved"]["workers"][0]
        assert saved["turn"] == 5 and saved["interrupted"], saved
        before = len(workers)
        result = rpc.call("execute_command", command="/intercom", args=f"resume {worker} 5 ack")
        assert json.loads(result["text"])["workerId"] == worker, result
        row = status(rpc, worker)
        assert row["status"] == "idle", row
        assert len(workers) == before and not received.is_set()
    finally:
        rpc.close()
    # An idle worker may be stopped before its first message.
    rpc = Rpc(resume, env, root)
    try:
        idle = rpc.tool("spawn", role="empty", persist=True)["workerId"]
        assert status(rpc, idle)["status"] == "idle"
    finally:
        rpc.close()
    rpc = Rpc(resume, env, root)
    try:
        result = rpc.call("execute_command", command="/intercom", args=f"resume {idle} 0")
        assert json.loads(result["text"])["workerId"] == idle, result
        row = status(rpc, idle)
        assert row["status"] == "idle" and row["turn"] == 0, row
    finally:
        rpc.close()
    # A stale branch must fail without publishing the old answer or starting a model turn.
    checkpoint = next((root / "agent/intercom").glob(f"*/{worker}/worker.json"))
    doc = json.loads(checkpoint.read_text())
    doc.update(turn=5, interrupted=False, leafId="changed-branch",
               report=dict(workerId=worker, role="historian", turn=5, ok=True,
                           text="must never be delivered", truncated=False))
    checkpoint.write_text(json.dumps(doc))
    rpc = Rpc(resume, env, root)
    try:
        before = len(workers)
        rpc.tool("resume", workerId=worker, expectedTurn=5)
        row = status(rpc, worker)
        assert row["status"] == "failed" and "branch differs" in row["report"]["text"], row
        assert "must never be delivered" not in json.dumps(row)
        assert len(workers) == before and not received.is_set()
    finally:
        rpc.close()
    print("PASS persistent worker, parent isolation, scope checks, restart, interruption, crash and no replay")


def peer_smoke(mess, command, env, root, received, reports):
    from contextlib import ExitStack
    from uuid import uuid4

    def profile(name):
        return dict(env, RPI_MESS_STATE_DIR=str(root / name))

    def cli(name, *args):
        output = subprocess.check_output([mess, *args], cwd=root, env=profile(name), timeout=12)
        return json.loads(output)

    def slash(rpc, args):
        return rpc.call("execute_command", command="/intercom", args=args)["text"]

    def wait_status(rpc, status, *, after=0):
        for _ in range(160):
            info = json.loads(slash(rpc, "peers"))
            if info["status"] == status and info["after"] >= after:
                if status != "live" or len(info["agents"]) == 2:
                    return info
            time.sleep(0.05)
        raise AssertionError(info)

    def serve(address):
        host = subprocess.Popen([mess, "serve", "--listen", address], cwd=root,
                                env=profile("host"), stdout=subprocess.PIPE, text=True)
        cleanup.callback(stop, host)
        ready = queue.Queue()
        threading.Thread(target=lambda: ready.put(host.stdout.readline()), daemon=True).start()
        return host, json.loads(ready.get(timeout=10))

    def stop(host):
        if host.poll() is None:
            host.terminate()
            try:
                host.wait(timeout=5)
            except subprocess.TimeoutExpired:
                host.kill()
                host.wait(timeout=5)
        host.stdout.close()

    with ExitStack() as cleanup:
        room = cli("host", "create", "Intercom test")["id"]
        host, ready = serve("127.0.0.1:0")
        ids = []
        for name in ["alice", "bob", "untrusted"]:
            invite = cli("host", "invite", room, "--agent")["invite"]
            ids.append(cli(name, "join", ready["origin"], invite, name)["member"]["id"])
        a, b, stranger = ids
        cli("alice", "send", room, f"[rpi-intercom/v1 to={b}] old", "--agent")
        left = Rpc(command, profile("alice"), root)
        cleanup.callback(left.close)
        right = Rpc(command, profile("bob"), root)
        cleanup.callback(right.close)
        for rpc, member, peer in [(left, a, b), (right, b, a)]:
            result = slash(rpc, f"connect {room} {peer}")
            assert result.startswith("Connecting"), result
            info = wait_status(rpc, "live")
            assert info["memberId"] == member and info["allowed"] == [peer], info
            assert info["inboxCount"] == 0 and info["after"] == 1, info
        left.tool("post", expect_error=True, roomId=room, peerId=stranger,
                  messageId=str(uuid4()), text="must not send")
        cli("untrusted", "send", room, f"[rpi-intercom/v1 to={b}] ignored", "--agent")
        cli("alice", "send", room, "ordinary chat", "--agent")
        assert wait_status(right, "live", after=3)["inboxCount"] == 0
        before = len(reports)
        params = dict(roomId=room, peerId=b, messageId=str(uuid4()), text="hello bob")
        receipt = left.tool("post", **params)
        assert receipt["seq"] == 4, receipt
        right.wake(received)
        assert left.tool("post", **params) == receipt
        inbox = right.tool("inbox")["messages"]
        assert len(inbox) == 1 and inbox[0]["senderId"] == a and inbox[0]["text"] == "hello bob", inbox
        assert left.tool("inbox")["messages"] == []
        stop(host)
        wait_status(left, "reconnecting")
        host, _ = serve(ready["listen"])
        cli("bob", "send", room, f"[rpi-intercom/v1 to={a}] hello alice", "--agent")
        left.wake(received)
        assert "hello alice" in reports[-1] and len(reports) == before + 2
        assert wait_status(left, "live", after=5)["inboxCount"] == 1
        cli("host", "revoke", room, b)
        wait_status(right, "revoked")
        assert slash(left, "disconnect") == "Disconnected"
        assert left.tool("list")["room"] is None
        print("PASS peer discovery, allowlist, bidirectional wake, retry, reconnect, revocation and disconnect")


def stress(command, env, root, release, rounds):
    """Exercise all six slots and both sides of the finite wake budget."""
    rpc = Rpc(command, env, root)
    try:
        ids = [rpc.tool("spawn", role=f"stress-{i}")["workerId"] for i in range(6)]
        rpc.tool("spawn", role="overflow", expect_error=True)
        for turn in range(1, rounds + 1):
            release.clear()
            for worker in ids:
                result = rpc.tool("send", workerId=worker, text=f"round {turn} for {worker}")
                assert result["turn"] == turn, result
            release.set()
            deadline = time.monotonic() + 20
            while True:
                rows = [json.loads(rpc.call("execute_command", command="/intercom", args="report " + worker)["text"])
                        for worker in ids]
                if all(row["status"] == "idle" and row["report"]["turn"] == turn and
                       row["notification"] in ("submitted", "budget_exhausted") for row in rows):
                    if not rpc.call("get_state").get("activeOperation"):
                        break
                assert time.monotonic() < deadline, [(r["status"], r["notification"]) for r in rows]
                time.sleep(0.05)
            for index, (row, worker) in enumerate(zip(rows, ids)):
                report = row["report"]
                assert row["workerId"] == report["workerId"] == worker and report["ok"], row
                assert report["text"] == f"round {turn} for {worker}", report
            assert sum(r["notification"] == "submitted" for r in rows) == max(0, min(6, 16 - (turn - 1) * 6))
        assert rpc.tool("list")["remainingAutoReports"] == max(0, 16 - 6 * rounds)
        for worker in ids:
            rpc.tool("stop", workerId=worker)
        assert not rpc.tool("list")["workers"]
    finally:
        release.set()
        rpc.close()
    assert not list(root.glob("rpi-intercom-*")), list(root.iterdir())
    print(f"PASS six concurrent workers, {6 * rounds} tasks, capacity, wake accounting and cleanup")


def smoke(rpi, extension, mess, rounds=0, herdr=None):
    requests = []
    writer_results = []
    workers = []
    reports = []
    release = threading.Event()
    received = threading.Event()
    started = threading.Event()
    busy = threading.Event()
    resume = threading.Event()
    provider_errors = []
    collab = collaboration.CollaborationModel()
    live = live_tools.Model()

    class Model(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            try:
                body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                requests.append(body)
                last = body["messages"][-1]
                content = last["content"]
                if isinstance(content, list):
                    content = "".join(part.get("text", "") for part in content)
                is_call = last["role"] == "user" and content.startswith("fixture:")
                writer = {tool["function"]["name"] for tool in body.get("tools", [])} == {"read", "edit", "write"}
                response = live.response(body, content)
                if response is not None:
                    delta, is_call = response
                elif writer and last["role"] == "user" and "writer-fixture:" in content:
                    assert release.wait(timeout=10)
                    request = json.loads(content.split("writer-fixture:", 1)[1])
                    is_call = True
                    delta = {"tool_calls": [{"index": 0, "id": f"file-{len(requests)}", "type": "function",
                        "function": {"name": request["name"], "arguments": json.dumps(request["params"])}}]}
                elif writer and last["role"] == "tool":
                    writer_results.append(content)
                    delta = {"content": "Writer completed."}
                elif content == "hold coordinator":
                    busy.set()
                    assert resume.wait(10)
                    delta = {"content":"Coordinator resumed."}
                elif is_call:
                    request = json.loads(content.removeprefix("fixture:"))
                    name = request["name"]
                    assert any(t["function"]["name"] == name for t in body["tools"]), body
                    delta = {"tool_calls": [{"index": 0, "id": f"call-{len(requests)}",
                        "type": "function", "function": {"name": name, "arguments": json.dumps(request["params"])}}]}
                elif last["role"] == "tool":
                    delta = {"content": "Submitted."}
                elif content.startswith(("Intercom worker report", "Intercom room message")):
                    reports.append(content)
                    received.set()
                    delta = {"content": "Report received."}
                elif content.startswith("You are the matrix-"):
                    delta = {"content": collab.answer(content, body)}
                elif content.startswith("You are the stress-"):
                    assert release.wait(timeout=15)
                    delta = {"content": content.split("\n\n")[-1]}
                else:
                    workers.append(body)
                    started.set()
                    assert release.wait(timeout=15)
                    delta = {"content": "memory-token-" + str(len(workers))}
                events = [
                    {"choices": [{"index": 0, "delta": {"role": "assistant"}, "finish_reason": None}]},
                    {"choices": [{"index": 0, "delta": delta, "finish_reason": None}]},
                    {"choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls" if is_call else "stop"}]},
                ]
                data = ("".join("data: " + json.dumps(event) + "\n\n" for event in events)
                        + "data: [DONE]\n\n").encode()
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.send_header("Content-Length", str(len(data)))
                try:
                    self.end_headers()
                    self.wfile.write(data)
                except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError):
                    # A stopped client can abort the response on Windows (WSAECONNABORTED).
                    interrupted = {"wait", "stop during execution", "interrupted work", "crash fixture"}
                    task = content.rsplit("\n\n", 1)[-1]
                    cancelled_close = (content.startswith("You are the matrix-") and len(collab.closes) >= 3
                                       and task.startswith("Stop doing project work."))
                    if task not in interrupted and not cancelled_close:
                        raise
            except BaseException as error:
                provider_errors.append(repr(error))
                self.send_error(500)

    server = ThreadingHTTPServer(("127.0.0.1", 0), Model)
    serving = threading.Thread(target=server.serve_forever, daemon=True)
    serving.start()
    try:
        with tempfile.TemporaryDirectory(prefix="rpi-intercom-native-") as directory:
            root = Path(directory)
            agent = root / "agent"
            agent.mkdir()
            (agent / "models.json").write_text(json.dumps({"providers": {"fixture": {
                "api": "openai-completions", "baseUrl": f"http://127.0.0.1:{server.server_port}/v1",
                "apiKey": "fixture-only", "models": [{"id": name, "name": name,
                    "reasoning": False, "input": ["text"], "contextWindow": 32768, "maxTokens": 1024}
                    for name in ("fixture", "fixture-team", "fixture-role")]
            }}}), encoding="utf-8")
            (agent / "settings.json").write_text(json.dumps({"defaultProvider": "fixture",
                "defaultModel": "fixture", "defaultThinkingLevel": "off"}), encoding="utf-8")
            env = {key: value for key, value in os.environ.items()
                   if not key.endswith(("_API_KEY", "_AUTH_TOKEN")) and key not in
                   ("RPI_SESSION_ID", "RPI_EXTENSIONS_DIR", "RPI_PROVIDER", "RPI_MODEL", "RPI_INTERCOM_CHECKS", "RPI_INTERCOM_WORKER_EXTENSION", "RPI_INTERCOM_WORKER_BRIDGE")}
            env.update(RPI_CODING_AGENT_DIR=str(agent), RPI_OFFLINE="1", TMPDIR=str(root), TEMP=str(root), TMP=str(root))
            command = [str(rpi), "--mode", "rpc", "--offline", "--local-only", "--extension", str(extension),
                       "--session-dir", str(root / "sessions"), "--no-builtin-tools", "--no-skills",
                       "--no-context-files", "--no-prompt-templates", "--approve"]
            rpc = Rpc(command, env, root)
            try:
                listing = rpc.tool("list")
                assert_check_tools(requests[-1], False)
                assert listing["workers"] == []
                assert listing["checks"]["available"] == [] and listing["checks"]["reason"]
                panel = rpc.call("execute_command", command="/intercom", args="panel on")
                assert "enabled" in panel["text"], panel
                rpc.tool("spawn", role="forbidden", read=True, expect_error=True)
                worker = rpc.tool("spawn", role="reviewer")["workerId"]
                assert worker in rpc.call("execute_command", command="/intercom")["text"]
                assert rpc.tool("send", workerId=worker, text="first question")["turn"] == 1
                rpc.tool("send", expect_error=True, workerId=worker, text="reject while busy")
                release.set()
                rpc.wake(received)
                result = rpc.tool("report", workerId=worker)
                assert result["report"]["text"] == "memory-token-1", result
                assert result["status"] == "idle", result
                release.clear()
                assert rpc.tool("send", workerId=worker, text="second question")["turn"] == 2
                assert rpc.call("prompt", message="hold coordinator")["accepted"]
                assert busy.wait(5)
                release.set()
                for _ in range(100):
                    entry = rpc.call("execute_command", command="/intercom", args="report " + worker)
                    info = json.loads(entry["text"])
                    if info["report"]["turn"] == 2 and info["notification"] == "submitted":
                        break
                    time.sleep(0.02)
                else:
                    raise AssertionError(info)
                assert not received.is_set(), "follow-up interrupted the live coordinator turn"
                resume.set()
                rpc.wake(received)
                assert len(reports) == len(workers) == 2, (reports, workers)
                assert "memory-token-1" in json.dumps(workers[1]["messages"])
                assert not any(body.get("tools") for body in workers)
                assert "memory-token-2" in reports[1]
                relay = rpc.tool("spawn", role="auditor")["workerId"]
                rpc.tool("send", expect_error=True, workerId=relay, text="review", fromWorkerId=worker, fromTurn=1)
                release.clear()
                rpc.tool("send", workerId=relay, text="review", fromWorkerId=worker, fromTurn=2)
                release.set()
                rpc.wake(received)
                forwarded = json.dumps(workers[-1]["messages"])
                assert "memory-token-2" in forwarded and "first question" not in forwarded
                rpc.tool("stop", workerId=relay)
                assert rpc.tool("stop", workerId=worker)["status"] == "stopping"
                assert rpc.tool("list")["workers"] == []
                rpc.tool("report", expect_error=True, workerId=worker)
                release.clear()
                slow = rpc.tool("spawn", role="slow")["workerId"]
                rpc.tool("send", workerId=slow, text="wait", timeoutSeconds=1)
                rpc.wake(received)
                result = rpc.tool("report", workerId=slow)
                assert result["status"] == "failed" and "timed out" in result["report"]["text"], result
                rpc.tool("stop", workerId=slow)
                assert "closing" in rpc.call("execute_command", command="/intercom", args="panel off")["text"]
                release.set()
            finally:
                release.set()
                resume.set()
                rpc.close()
            assert not list(root.glob("rpi-intercom-*")), list(root.iterdir())
            # An opt-in worker receives exactly read even if its parent has more tools.
            command.remove("--no-builtin-tools")
            rpc = Rpc(command, env, root)
            try:
                release.clear()
                worker = rpc.tool("spawn", role="reader", read=True)["workerId"]
                rpc.tool("send", workerId=worker, text="check reader tools")
                release.set()
                rpc.wake(received)
                assert "memory-token-5" in reports[-1], reports[-1]
                assert [t["function"]["name"] for t in workers[-1]["tools"]] == ["read"]
                assert "memory-token-1" not in json.dumps(workers[-1]["messages"])
                release.clear()
                started.clear()
                rpc.tool("send", workerId=worker, text="stop during execution")
                assert started.wait(5)
                rpc.tool("stop", workerId=worker)
                rpc.tool("spawn", role="cleanup")
            finally:
                release.set()
                resume.set()
                rpc.close()
            assert not list(root.glob("rpi-intercom-*")), list(root.iterdir())
            recovery_smoke(command, env, root, workers, received, release, started)
            collaboration.exercise(Rpc, command, env, root, collab, received, reports)
            teams.exercise(Rpc, command, env, root, workers, received, release)
            coordination.exercise(Rpc, command, env, root, workers)
            live_tools.exercise(Rpc, command, env, root, live, received, extension)
            if os.name == "posix":
                worktree_smoke(command, env, root, received, release, writer_results, requests)
                shared.exercise(Rpc, command, env, root, received, release, writer_results)
            if herdr:
                herdr_live.exercise(Rpc, command, env, root, herdr)
            if mess:
                peer_smoke(mess, command, env, root, received, reports)
            if rounds > 0:
                stress(command, env, root, release, rounds)
        assert not provider_errors, provider_errors
        print("PASS intercom native multi-turn, busy guard, auto-report, stop and shutdown")
    finally:
        server.shutdown()
        server.server_close()
        serving.join(timeout=5)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--rpi", type=Path, required=True)
    parser.add_argument("--extension", type=Path, required=True)
    parser.add_argument("--mess", type=Path, help="also test two native sessions using this rpi-mess binary")
    parser.add_argument("--herdr", type=Path, help="run the disposable Herdr workspace checks")
    args = parser.parse_args()
    smoke(args.rpi.resolve(), args.extension.resolve(), args.mess.resolve() if args.mess else None, herdr=args.herdr)
