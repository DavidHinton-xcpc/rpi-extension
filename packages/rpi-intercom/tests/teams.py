"""Project template startup and record compatibility in the real native host."""
import json
import time


def exercise(Rpc, command, env, root, workers, received, release):
    project = root / "template project"
    settings = project / ".rpi"
    settings.mkdir(parents=True)
    path = settings / "intercom.json"
    catalog = {
        "version": 1,
        "model": {"provider": "fixture", "id": "fixture-team"},
        "workers": [
            {"name": "author", "role": "template author", "responsibility": "Keep sections short", "timeoutSeconds": 40},
            {"name": "reviewer", "role": "template reviewer", "model": {"provider": "fixture", "id": "fixture-role"}},
        ],
        "teams": [{"name": "delivery", "workers": ["author", "reviewer"]}],
    }
    path.write_text(json.dumps(catalog), encoding="utf-8")
    (settings / "intercom-rules.md").write_text("Use compact review notes.\n", encoding="utf-8")
    (settings / "intercom-panel.json").write_text(json.dumps(dict(autoOpen=False, placement="footer")), encoding="utf-8")
    restricted = Rpc(command + ["--no-builtin-tools"], env, project)
    try:
        restricted.tool("spawn", template="author", read=True, expect_error=True)
        assert not restricted.tool("list")["workers"]
    finally:
        restricted.close()
    rpc = Rpc(command, env, project)

    def ready(id):
        for _ in range(300):
            row = json.loads(rpc.call("execute_command", command="/intercom", args=f"report {id}")["text"])
            if row["status"] not in ("starting", "restoring"):
                assert row["status"] == "idle", row
                return row
            time.sleep(0.02)
        raise AssertionError(f"worker {id} did not become idle")

    try:
        before = len(workers)
        parent = rpc.call("get_state")["sessionId"]
        rows = rpc.tool("list")
        assert not rows["workers"] and "templates" not in rows
        templates = rpc.tool("list", templates=True)["templates"]
        assert templates["teams"] == catalog["teams"]
        assert [row["model"]["id"] for row in templates["workers"]] == ["fixture-team", "fixture-role"]
        rpc.tool("start_team", name="delivery", read=True, expect_error=True)
        rpc.tool("spawn", template="author", role="override", expect_error=True)
        rpc.tool("spawn", template="author", provider="fixture", expect_error=True)
        assert not rpc.tool("list")["workers"]
        panel = rpc.call("execute_command", command="/intercom", args="panel status")
        assert json.loads(panel["text"])["preferences"]["placement"] == "footer"
        started = rpc.tool("start_team", name="delivery", persist=True, projectRules=True)
        assert started["status"] == "submitted", started
        assert [row["template"] for row in started["workers"]] == ["author", "reviewer"]
        a, b = [ready(row["workerId"]) for row in started["workers"]]
        assert [a["model"], b["model"]] == ["fixture-team", "fixture-role"]
        assert not any(row["read"] or row["collaborate"] or "worktree" in row for row in (a, b))
        assert not rpc.tool("list")["collaboration"]["links"] and len(workers) == before
        rpc.tool("start_team", name="delivery", expect_error=True)
        override = rpc.tool("spawn", template="reviewer", provider="fixture", model="fixture")
        assert ready(override["workerId"])["model"] == "fixture"
        for i in range(3):
            rpc.tool("spawn", role=f"manual {i}")
        assert len(rpc.tool("list")["workers"]) == 6
        rpc.tool("start_team", name="delivery", expect_error=True)
        release.clear()
        rpc.tool("send", workerId=a["workerId"], text="Confirm template instructions")
        release.set()
        rpc.wake(received)
        assert workers[-1]["model"] == "fixture-team"
        assert a["profile"]["timeoutSeconds"] == 40 and a["profile"]["revision"] == 0
        assert "Use compact review notes." in json.dumps(workers[-1]["messages"])
        assert "Keep sections short" in json.dumps(workers[-1]["messages"])
        assert not workers[-1].get("tools")
    finally:
        release.set()
        rpc.close()

    path.unlink()
    saved_session, = (root / "sessions").rglob(f"*_{parent}.jsonl")
    rpc = Rpc(command + ["--session", saved_session], env, project)
    try:
        before = len(workers)
        rows = rpc.tool("list", saved=True, templates=True)
        assert "missing" in rows["templates"]["reason"]
        saved = {row["workerId"]: row for row in rows["saved"]["workers"]}
        assert saved[a["workerId"]]["template"] == "author"
        rpc.tool("resume", workerId=a["workerId"], expectedTurn=1)
        restored = ready(a["workerId"])
        assert restored["profile"] == a["profile"] and restored["model"] == a["model"]
        assert restored["template"] == "author" and len(workers) == before
        rpc.tool("forget", workerId=a["workerId"], expect_error=True)
        rpc.tool("prune", workerId=a["workerId"], expectedTurn=1, confirm=True, expect_error=True)
        # Shut down the parent and reopen before pruning so the lease is released.
        rpc.close()
        rpc = Rpc(command + ["--session", saved_session], env, project)
        rpc.tool("prune", workerId=a["workerId"], expectedTurn=1, confirm=False, expect_error=True)
        rpc.tool("prune", workerId=a["workerId"], expectedTurn=0, confirm=True, expect_error=True)
        pruned = rpc.tool("prune", workerId=a["workerId"], expectedTurn=1, confirm=True)
        assert pruned["status"] == "pruned", pruned
        rpc.tool("resume", workerId=a["workerId"], expectedTurn=1, expect_error=True)
        records = rpc.tool("list", saved=True)["saved"]["workers"]
        assert [item["workerId"] for item in records] == [b["workerId"]]
        path.write_text('{"version":1,"workers":[]}', encoding="utf-8")
        assert "reason" in rpc.tool("list", templates=True)["templates"]
        rpc.tool("start_team", name="delivery", expect_error=True)
        vanilla = rpc.tool("spawn", role="standalone")
        assert ready(vanilla["workerId"])["model"] == "fixture"
    finally:
        rpc.close()
    print("PASS project template discovery, team admission, model defaults, tool isolation and saved recovery without config")
