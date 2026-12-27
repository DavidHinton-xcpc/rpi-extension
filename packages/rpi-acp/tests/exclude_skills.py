"""Real ACP and native skill discovery across reload and restore, without model calls."""
import argparse
import os
from pathlib import Path
import tempfile
import time

from restart import Client, announced_skills, fixture_environment


def write_skill(root, name):
    path = root / "skills" / name / "SKILL.md"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(f"---\nname: {name}\ndescription: Fixture {name}\n---\nBody\n", encoding="utf-8")


def check(command, native):
    with tempfile.TemporaryDirectory(prefix="acp-exclude-skills-") as directory:
        root = Path(directory)
        env = dict(os.environ, **fixture_environment(root))
        env.update(RPI_BIN=native, RPI_ACP_SESSION_DIR=str(root / "sessions"), RPI_ACP_NO_AUTO_REGISTER_ZED="1")
        workspace = root / "workspace"
        project = workspace / ".rpi"
        write_skill(project, "mail")
        write_skill(root / "agent", "goal")
        write_skill(project, "mailer")
        launch = command + ["--exclude-skills", "mail,later", "--exclude-skills=goal"]
        session = None
        expected = {"skill:mailer"}
        for method in ("session/new", "session/load", "session/resume"):
            # A fresh launch without exclusions sees every original resource.
            if method == "session/resume":
                launch = command
                expected.update({"skill:mail", "skill:goal", "skill:later"})
            client = Client(launch, env)
            try:
                response, _ = client.request("initialize", {"protocolVersion": 1})
                assert "result" in response, response
                params = {"cwd": str(workspace), "mcpServers": []}
                if session:
                    params["sessionId"] = session
                response, _ = client.request(method, params)
                assert "result" in response, (response, client.errors)
                if not session:
                    session = response["result"]["sessionId"]
                # Initial command discovery follows the session response.
                deadline = time.monotonic() + 10
                names = None
                while names is None:
                    frame = client.output.get(timeout=max(0, deadline - time.monotonic()))
                    names = announced_skills(frame, session)
                assert names == expected, (method, names, expected)
                if method == "session/new":
                    write_skill(project, "later")
                    write_skill(project, "added")
                    expected.add("skill:added")
                    result, frames = client.request("session/prompt", {
                        "sessionId": session, "prompt": [{"type": "text", "text": "/reload"}]})
                    assert result.get("result", {}).get("stopReason") == "end_turn", (result, client.errors)
                    assert expected in [announced_skills(frame, session) for frame in frames], frames
                closed, _ = client.request("session/close", {"sessionId": session})
                assert "result" in closed, closed
            finally:
                client.close()
        print(f"PASS {command[0]} skill commands on new, reload, load and unfiltered resume")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--bridge", required=True)
    parser.add_argument("--rpi", required=True)
    parser.add_argument("--extension")
    args = parser.parse_args()
    check([args.bridge], args.rpi)
    if args.extension:
        check([args.rpi, "--acp", "--no-session", "--local-only", "--extension", args.extension], args.rpi)
