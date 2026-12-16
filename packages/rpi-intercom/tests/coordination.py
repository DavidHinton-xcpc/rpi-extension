"""Exercise project activation and coordinator ownership across real sessions."""
from concurrent.futures import ThreadPoolExecutor
import json
import time


def exercise(Rpc, command, env, root, workers):
    project = root / "coordinated project"
    project.mkdir()
    settings = project / ".rpi"
    marker = settings / "intercom-coordination.json"
    before = len(workers)

    def slash(rpc, action):
        return rpc.call("execute_command", command="/intercom", args="project " + action)["text"]

    sessions = []
    try:
        for _ in range(2):
            sessions.append(Rpc(command, env, project))
        assert json.loads(slash(sessions[0], "status"))["enabled"] is False
        assert not marker.exists() and not (settings / ".rpi-registry-locks" / marker.name).exists(), (
            "status must be read-only before activation")
        with ThreadPoolExecutor(max_workers=2) as pool:
            receipts = list(pool.map(lambda rpc: slash(rpc, "activate"), sessions))
        owners = [i for i, text in enumerate(receipts) if text.startswith("{") and json.loads(text)["coordinator"]]
        elected, = owners
        owner, other = sessions[elected], sessions[1 - elected]
        assert "already in use" in receipts[1 - elected], receipts
        assert json.loads(marker.read_text(encoding="utf-8")) == {"version": 1}
        assert owner.tool("activate")["coordinator"], "repeating the tool is idempotent"
        assert json.loads(slash(other, "status"))["coordinator"] is False
        assert not owner.tool("list")["workers"] and not other.tool("list")["workers"]
        assert len(workers) == before, "activation must not assign any work"

        (settings / "intercom.json").write_text(json.dumps({"version": 1,
            "workers": [{"name": "writer", "role": "writer"}],
            "teams": [{"name": "delivery", "workers": ["writer"]}]}), encoding="utf-8")
        for tool, args in [("spawn", {"role": "contender"}), ("start_team", {"name": "delivery"})]:
            rejection = other.tool(tool, expect_error=True, **args)
            assert "requires the coordinator lease" in rejection["content"][0]["text"], rejection
        worker = owner.tool("spawn", role="leased writer")["workerId"]
        assert "wait for cleanup" in slash(owner, "release")
        owner.tool("stop", workerId=worker)
        deadline = time.monotonic() + 8
        while True:
            reply = slash(owner, "release")
            if reply.startswith("{"):
                assert json.loads(reply)["coordinator"] is False
                break
            assert "wait for cleanup" in reply and time.monotonic() < deadline, reply
            time.sleep(.05)
        assert json.loads(slash(other, "activate"))["coordinator"] is True
        other.tool("spawn", role="owned until shutdown")
        other.close()
        sessions.remove(other)
        assert json.loads(slash(owner, "activate"))["coordinator"] is True
        assert json.loads(slash(owner, "release"))["enabled"] is True
        marker.write_text('{"version":2}', encoding="utf-8")
        assert "invalid project Intercom coordination file" in slash(owner, "activate")
        assert marker.read_text(encoding="utf-8") == '{"version":2}'
    finally:
        for rpc in sessions:
            rpc.close()
    print("PASS explicit project activation, concurrent election, launch gating, shutdown release and invalid marker preservation")
