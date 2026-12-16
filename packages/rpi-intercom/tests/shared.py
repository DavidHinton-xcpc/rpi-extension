"""Verify direct project edits through the same native text file proxy."""
import json
import time


def exercise(Rpc, command, env, root, received, release, writer_results):
    project = root / "shared project"
    project.mkdir()
    shared = project / "notes.txt"
    private = project / "private.txt"
    shared.write_text("old\n", encoding="utf-8")
    private.write_text("unchanged\n", encoding="utf-8")
    (project / "linked.txt").symlink_to(private)
    rpc = Rpc(command, env, project)

    def state(id, status):
        deadline = time.monotonic() + 8
        while time.monotonic() < deadline:
            row = json.loads(rpc.call("execute_command", command="/intercom", args="report " + id)["text"])
            if row["status"] == status:
                return row
            time.sleep(0.03)
        raise AssertionError(row)

    try:
        parent = rpc.call("get_state")["sessionId"]
        rpc.tool("spawn", role="mixed", sharedPaths=["notes.txt"], writePaths=["notes.txt"], expect_error=True)
        worker = rpc.tool("spawn", role="shared author", sharedPaths=["notes.txt", "linked.txt"], persist=True)["workerId"]
        row = state(worker, "idle")
        assert row["sharedPaths"] == ["linked.txt", "notes.txt"] and "worktree" not in row
        competitor = rpc.tool("spawn", role="same project", sharedPaths=["private.txt"])["workerId"]
        rpc.wake(received)
        assert "another shared writer" in state(competitor, "failed")["report"]["text"]
        rpc.tool("forget", workerId=competitor)
        before = len(writer_results)
        for name, args in [
            ("read", {"path":"private.txt"}),
            ("write", {"path":"linked.txt", "content":"must be rejected"}),
            ("write", {"path":"notes.txt", "content":"updated in shared project\n"}),
        ]:
            release.clear()
            rpc.tool("send", workerId=worker, text="writer-fixture:" + json.dumps(dict(name=name,params=args)))
            release.set()
            rpc.wake(received)
        assert len(writer_results) == before+3
        assert "unchanged" not in writer_results[before]
        assert private.read_text(encoding="utf-8") == "unchanged\n"
        assert shared.read_text(encoding="utf-8") == "updated in shared project\n"
        rpc.tool("changes", workerId=worker, expect_error=True)
    finally:
        release.set()
        rpc.close()

    session, = (root / "sessions").rglob(f"*_{parent}.jsonl")
    rpc = Rpc(command+["--session",session],env,project)
    try:
        rpc.tool("resume", workerId=worker, expectedTurn=3)
        assert state(worker,"idle")["sharedPaths"] == ["linked.txt", "notes.txt"]
    finally:
        rpc.close()
    print("PASS shared project edits, exclusive writer, denied unlisted reads and symlinks, and persisted scope on resume")
