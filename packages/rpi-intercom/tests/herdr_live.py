"""Exercise tab/split ownership against a disposable local Herdr server."""
import json
import os
from pathlib import Path
import subprocess
import time


def exercise(Rpc, command, env, root, binary):
    binary = Path(binary).resolve(strict=True)
    scratch = root / "herdr"
    scratch.mkdir()
    project = scratch / "project with spaces"
    project.mkdir()
    socket = scratch / "h.sock"
    # No connection to the user's workspace, cache or settings.
    env = {key: value for key, value in env.items() if not key.startswith(("HERDR_", "HC_"))}
    env.update(HERDR_SOCKET_PATH=str(socket), HERDR_CONFIG_PATH=str(scratch / "config.toml"),
               XDG_CONFIG_HOME=str(scratch / "config"), XDG_CACHE_HOME=str(scratch / "cache"),
               XDG_STATE_HOME=str(scratch / "state"), SHELL="/bin/sh")
    (scratch / "config.toml").write_text("", encoding="utf-8")
    log = scratch / "server.log"

    def herdr(*args):
        return subprocess.check_output([binary, *args], env=env, cwd=project, text=True, timeout=8)

    with log.open("w", encoding="utf-8") as output:
        server = subprocess.Popen([binary, "server"], cwd=project, env=env,
                                  stdin=subprocess.DEVNULL, stdout=output, stderr=output)
    try:
        deadline = time.monotonic() + 10
        while not socket.exists():
            assert server.poll() is None and time.monotonic() < deadline, log.read_text()
            time.sleep(0.05)
        workspace = json.loads(herdr("workspace", "create", "--cwd", project, "--label", "Disposable Intercom fixture"))["result"]
        original = workspace["root_pane"]["pane_id"]
        workspace_id = workspace["workspace"]["workspace_id"]
        baseline = json.loads(herdr("pane", "get", original))["result"]["pane"]
        launch = dict(env, HERDR_ENV="1", HERDR_BIN_PATH=str(binary), HERDR_PANE_ID=original,
                      HERDR_WORKSPACE_ID=workspace_id)
        rpc = Rpc(command, launch, project)
        try:
            worker = rpc.tool("spawn", role="Herdr viewer")["workerId"]
            def slash(args):
                return rpc.call("execute_command", command="/intercom", args=args)["text"]
            for placement in ("tab", "right", "down"):
                opened = slash(f"terminal open {worker} {placement}")
                assert opened.startswith("{"), (placement, opened, rpc.errors)
                view = json.loads(opened)
                assert view["pane"] != original
                panes = json.loads(herdr("pane", "list", "--workspace", workspace_id))["result"]["panes"]
                assert {p["pane_id"] for p in panes} == {original, view["pane"]}, panes
                assert (view["tab"] != baseline["tab_id"]) == (placement == "tab")
                assert "already has" in slash(f"terminal open {worker} {placement}")
                deadline = time.monotonic() + 8
                while worker not in herdr("pane", "read", view["pane"], "--source", "visible").replace("\n", ""):
                    assert time.monotonic() < deadline, herdr("pane", "read", view["pane"], "--source", "visible")
                    time.sleep(.08)
                pane = json.loads(herdr("pane", "get", view["pane"]))["result"]["pane"]
                herdr("pane", "rename", view["pane"], "Changed by user")
                assert "ownership changed" in slash(f"terminal close {worker}")
                herdr("pane", "rename", view["pane"], pane["label"])
                closed = slash(f"terminal close {worker}")
                assert closed.startswith("{"), (placement, closed, rpc.errors)
                assert json.loads(closed)["status"] == "closed"
                remaining = json.loads(herdr("pane", "list", "--workspace", workspace_id))["result"]["panes"]
                assert [p["pane_id"] for p in remaining] == [original]
                assert json.loads(slash("terminal list")) == []
        finally:
            rpc.close()
    finally:
        if server.poll() is None:
            subprocess.run([binary, "server", "stop"], env=env, cwd=project, timeout=5, capture_output=True)
            try:
                server.wait(timeout=5)
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait(timeout=5)
    print("PASS disposable Herdr server, independent tab, splits, ownership guard and sibling preservation")
