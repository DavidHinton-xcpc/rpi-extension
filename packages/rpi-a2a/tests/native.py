"""Exercise the standalone A2A binary with native rpi and a loopback mock model."""

import argparse
from contextlib import ExitStack
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from uuid import uuid4


sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "rpi-mess" / "tests"))
from native_https import A2A, line_from, mock_model, model_request, native_env, send_message, stop


def run(binary, rpi, plugin=None):
    with tempfile.TemporaryDirectory(prefix="rpi-a2a-native-") as temp, ExitStack() as cleanup:
        model = mock_model(cleanup)
        token = f"standalone-fixture-{uuid4().hex}"
        env = dict(native_env(Path(temp), model), RPI_A2A_TOKEN=token,
                   RPI_A2A_LISTEN="127.0.0.1:0", RPI_A2A_PROVIDER="anthropic",
                   RPI_A2A_MODEL="claude-sonnet-4-5")
        args = ([rpi, "--offline", "--local-only", "--extension", plugin, "--a2a"]
                if plugin else [binary, "--rpi", rpi])
        process = subprocess.Popen(args, cwd=temp, env=env, text=True,
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        cleanup.callback(stop, process)
        cleanup.callback(model.release_task.set)
        ready = line_from(process.stderr).strip()
        prefix = "rpi-a2a listening on "
        if plugin and ready.startswith("[rpi] running in headless mode"):
            ready = line_from(process.stderr).strip()
        assert ready.startswith(prefix), ready
        address, separator, endpoint = ready[len(prefix):].partition(", advertising ")
        assert separator and address.startswith("127.0.0.1:"), ready
        origin = f"http://{address}"
        assert endpoint == origin + "/a2a", ready

        a2a = A2A(origin, token)
        a2a.check_card("rpi")
        denied = send_message("denied", "Unauthorized standalone prompt")
        a2a.assert_unauthorized("SendMessage", denied)
        a2a.assert_unauthorized("SendMessage", denied, token="wrong-fixture-token")

        prompt = "A2A standalone fixture task"
        params = send_message("standalone-fixture-message", prompt)
        task = a2a.rpc("SendMessage", params, "standalone-send")["task"]
        task_id = task["id"]
        assert task_id and task["status"]["state"] == "TASK_STATE_SUBMITTED", task
        assert a2a.rpc("SendMessage", params, "standalone-retry")["task"]["id"] == task_id
        a2a.assert_unauthorized("GetTask", {"id": task_id})
        route, request = model_request(model, process)
        assert route.endswith("/v1/messages") and prompt in json.dumps(request["messages"]), request
        assert not request.get("tools"), request
        completed = a2a.completed_task(task_id)
        assert a2a.rpc("SendMessage", params, "standalone-completed-retry")["task"] == completed

        # Hold the mock response until CancelTask has canceled a working native run.
        cancel_prompt = "Queued fixture task for standalone cancellation"
        cancel_params = send_message("standalone-cancel-message", cancel_prompt)
        task = a2a.rpc("SendMessage", cancel_params, "cancel-send")["task"]
        cancel_id = task["id"]
        assert cancel_id and cancel_id != task_id, task
        _, request = model_request(model, process)
        assert cancel_prompt in json.dumps(request["messages"]), request
        assert a2a.rpc("GetTask", {"id": cancel_id}, "get-working")["status"]["state"] == "TASK_STATE_WORKING"
        canceled = a2a.rpc("CancelTask", {"id": cancel_id}, "cancel")
        assert canceled["id"] == cancel_id and canceled["status"]["state"] == "TASK_STATE_CANCELED", canceled
        assert not canceled.get("artifacts"), canceled
        model.release_task.set()
        assert a2a.rpc("GetTask", {"id": cancel_id}, "get-canceled") == canceled
        assert model.requests.empty()
        entry = "native --a2a extension" if plugin else "standalone A2A binary"
        print(f"Passed {entry} discovery, authentication, task results, deduplication and cancellation")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path("target/debug/rpi-a2a"))
    parser.add_argument("--rpi", default=shutil.which("rpi"))
    parser.add_argument("--plugin", type=Path, help="exercise rpi --a2a using this extension")
    args = parser.parse_args()
    if not args.rpi:
        parser.error("rpi executable is required")
    plugin = str(args.plugin.resolve(strict=True)) if args.plugin else None
    binary = None if plugin else str(args.binary.resolve(strict=True))
    run(binary, str(Path(args.rpi).resolve(strict=True)), plugin)
