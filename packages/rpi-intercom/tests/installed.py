"""Check a local distribution archive, project install, native RPC and removal.

No network or global registration. Use Python 3.11+ and a plugin-enabled rpi.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import zipfile

from native import Rpc, smoke

PACKAGE = Path(__file__).resolve().parents[1]
NAME = "rpi-intercom"
VERSION = tomllib.loads((PACKAGE / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
TOOLS = {"intercom_" + name for name in (
    "activate", "forget", "prune", "probe", "activity", "start_team", "configure_worker", "reload_worker", "close_worker", "link", "spawn", "send", "list", "report", "stop", "post", "inbox", "resume", "changes", "check", "integrate")}


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def round_trip(library, root):
    # Exercise the same single-library archive writer as release-assets.yml.
    assets = runpy.run_path(str(PACKAGE.parents[1] / ".github/scripts/prebuilt-assets.py"))
    suffix = ".zip" if os.name == "nt" else ".tar.gz"
    archive = root / (NAME + "-" + VERSION + suffix)
    assets["archive_library"](library, archive)
    names = [library.name]
    extracted = root / "unpacked" / library.name
    extracted.parent.mkdir()
    if suffix == ".zip":
        with zipfile.ZipFile(archive) as zipped:
            assert zipped.namelist() == names
            with zipped.open(library.name) as source, extracted.open("wb") as output:
                shutil.copyfileobj(source, output)
    else:
        with tarfile.open(archive) as tar:
            assert tar.getnames() == names and tar.getmember(library.name).isfile()
            with tar.extractfile(library.name) as source, extracted.open("wb") as output:
                shutil.copyfileobj(source, output)
    assert digest(extracted) == digest(library)
    print("PASS archive", archive.name, archive.stat().st_size, "bytes, sha256", digest(archive), flush=True)
    return extracted


def installed(rpi, library, mess, rounds, herdr=None):
    with tempfile.TemporaryDirectory(prefix="intercom-package-") as scratch:
        # The resource manager rejects symlinked parents (including macOS /var).
        root = Path(scratch).resolve()
        source = round_trip(library, root)
        agent, project = root / "agent", root / "project with spaces"
        agent.mkdir()
        project.mkdir()
        env = dict(os.environ, RPI_CODING_AGENT_DIR=str(agent), RPI_OFFLINE="1")
        for var in ("RPI_EXTENSIONS_DIR", "RPI_INTERCOM_CHECKS", "RPI_SESSION_ID", "RPI_MODEL", "RPI_PROVIDER"):
            env.pop(var, None)

        def manage(*args):
            proc = subprocess.run([rpi, *args, "--scope", "project"], cwd=project, env=env,
                                  capture_output=True, text=True, encoding="utf-8", timeout=30)
            reply = json.loads(proc.stdout)
            assert proc.returncode == 0 and reply["success"] and reply["scope"] == "project", reply
            return reply["data"]

        assert not manage("extension", "list")["resources"]
        manage("import", "extension", NAME, "--path", source, "--version", VERSION)
        try:
            resource, = manage("extension", "inspect", NAME)["resources"]
            path = Path(resource["path"]).resolve(strict=True)
            # Windows canonical paths from Rust can use the extended-length
            # prefix even when Python spells the same directory as a drive path.
            assert any(parent.samefile(project) for parent in path.parents), (path, project)
            assert resource["version"] == VERSION, resource["version"]
            assert resource["installed"] and resource["name"] == NAME
            # On macOS the host may sign the installed copy again.
            assert resource["observed"]["files"][0]["sha256"] == digest(path)
            if sys.platform == "darwin":
                subprocess.run(["/usr/bin/codesign", "--verify", path], check=True, timeout=10)
            else:
                assert digest(path) == digest(source)
            (agent / "models.json").write_text(json.dumps({"providers":{"fixture":{
                "api":"openai-completions", "baseUrl":"http://127.0.0.1:1/v1", "apiKey":"fixture-only",
                "models":[{"id":"fixture","name":"fixture","reasoning":False,"input":["text"],
                           "contextWindow":32768,"maxTokens":1024}]}}}), encoding="utf-8")
            selection = root / "resources.json"
            selection.write_text(json.dumps({"version":1,"extensions":[str(path)],"instructions":[],
                                            "skills":[],"tools":{"mode":"default"}}), encoding="utf-8")
            rpc = Rpc([rpi, "--mode", "rpc", "--offline", "--provider", "fixture", "--model", "fixture",
                       "--resource-config", selection, "--session-dir", root / "sessions"], env, project)
            try:
                state = rpc.call("get_resource_state")
                loaded, = state["loadedExtensions"]
                assert Path(loaded["path"]).samefile(path), (loaded["path"], path)
                assert {t for t in state["modelEffectiveTools"] if t.startswith("intercom_")} == TOOLS
                assert "intercom" in {c["name"] for c in rpc.call("get_commands")["commands"]}
                assert "0 workers" in rpc.call("execute_command", command="/intercom")["text"]
            finally:
                rpc.close()
            print(f"PASS installed library, exact resource selection, {len(TOOLS)} tools and /intercom", flush=True)
            smoke(rpi, path, mess, rounds, herdr)
        finally:
            manage("extension", "remove", NAME)
        assert not path.exists() and not manage("extension", "list")["resources"]
        print("PASS project removal")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rpi", type=Path, required=True)
    parser.add_argument("--extension", type=Path, required=True)
    parser.add_argument("--mess", type=Path, required=True)
    parser.add_argument("--rounds", type=int, default=4, help="extra six-worker rounds, 0 disables")
    parser.add_argument("--herdr", type=Path, help="run the disposable Herdr workspace checks")
    args = parser.parse_args()
    installed(args.rpi.resolve(strict=True), args.extension.resolve(strict=True),
              args.mess.resolve(strict=True), args.rounds, args.herdr)
