"""Exercise rpi-mess through a loopback HTTPS proxy and a real native rpi."""

import argparse
from contextlib import ExitStack
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
from queue import Empty, Queue
import shutil
import ssl
import subprocess
import sys
import tempfile
from threading import Event, Thread
from time import monotonic, sleep
from urllib.parse import urlsplit
from uuid import uuid4


def read_json_message(handler):
    size = int(handler.headers.get("Content-Length", 0))
    return handler.rfile.read(size)


class QuietHandler(BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass


class Proxy(QuietHandler):
    def forward(self):
        stream = self.path.partition("?")[0].endswith("/events")
        if stream and self.server.pause_streams.is_set():
            self.send_error(503)
            return
        body = read_json_message(self)
        backend = http.client.HTTPConnection(*self.server.backend, timeout=12)
        try:
            headers = {
                name: self.headers[name]
                for name in ("Content-Type", "Authorization", "X-Rpi-Mess-After-Id", "A2A-Version")
                if name in self.headers
            }
            backend.request(self.command, self.path, body=body, headers=headers)
            response = backend.getresponse()
            ordinary_reply = self.path.endswith("/messages") and body and json.loads(body).get("replyTo")
            task_result = self.path.endswith("/finish")
            if (self.command == "POST" and (ordinary_reply or task_result)
                    and self.server.drop_reply.is_set()):
                assert response.status == 200
                self.server.drop_reply.clear()
                # The room host has committed the reply. Lose its acknowledgement.
                self.close_connection = True
                return
            self.send_response(response.status)
            for name in ("Content-Type", "Content-Length", "Cache-Control", "WWW-Authenticate"):
                if (value := response.getheader(name)) is not None:
                    self.send_header(name, value)
            self.end_headers()
            if response.getheader("Content-Type", "").startswith("text/event-stream"):
                while chunk := response.readline():
                    if self.server.pause_streams.is_set():
                        self.server.interrupted_stream.set()
                        return
                    self.wfile.write(chunk)
                    self.wfile.flush()
            else:
                self.wfile.write(response.read())
        except (BrokenPipeError, ConnectionResetError):
            pass
        finally:
            backend.close()

    do_GET = do_POST = forward


class Model(QuietHandler):
    def do_POST(self):
        body = json.loads(read_json_message(self))
        self.server.requests.put((self.path, body))
        prompt = json.dumps(body["messages"])
        if "Fail fixture task" in prompt:
            payload = b'{"type":"error","error":{"type":"invalid_request_error","message":"fixture model failure"}}'
            self.send_response(400)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
            return
        if "Queued fixture task" in prompt:
            assert self.server.release_task.wait(timeout=10)
        events = [
            {"type": "message_start", "message": {
                "id": "msg_rpi_mess_fixture", "type": "message", "role": "assistant",
                "content": [], "model": body["model"], "stop_reason": None,
                "usage": {"input_tokens": 11, "output_tokens": 0},
            }},
            {"type": "content_block_start", "index": 0,
             "content_block": {"type": "text", "text": ""}},
            {"type": "content_block_delta", "index": 0,
             "delta": {"type": "text_delta", "text": "Fixture reply"}},
            {"type": "content_block_stop", "index": 0},
            {"type": "message_delta", "delta": {"stop_reason": "end_turn"},
             "usage": {"output_tokens": 3}},
            {"type": "message_stop"},
        ]
        payload = "".join(
            f"event: {event['type']}\ndata: {json.dumps(event)}\n\n" for event in events
        ).encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(payload)))
        try:
            self.end_headers()
            self.wfile.write(payload)
        except (BrokenPipeError, ConnectionResetError):
            if "standalone cancellation" not in prompt:
                raise


def certificates(root):
    steps = [
        ["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2",
         "-subj", "/CN=rpi-mess-fixture-root", "-keyout", "ca.key", "-out", "ca.pem",
         "-addext", "basicConstraints=critical,CA:TRUE",
         "-addext", "keyUsage=critical,keyCertSign,cRLSign",
         "-addext", "subjectKeyIdentifier=hash"],
        ["req", "-new", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=127.0.0.1",
         "-keyout", "server.key", "-out", "server.csr"],
        ["x509", "-req", "-in", "server.csr", "-CA", "ca.pem", "-CAkey", "ca.key",
         "-CAcreateserial", "-days", "2", "-extfile", "certificate.ext", "-out", "server.pem"],
    ]
    (root / "certificate.ext").write_text(
        "subjectAltName=IP:127.0.0.1\nextendedKeyUsage=serverAuth\n"
        "authorityKeyIdentifier=keyid:always\n", encoding="ascii"
    )
    for args in steps:
        subprocess.run(["openssl", *args], cwd=root, check=True, capture_output=True, timeout=15)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(root / "server.pem", root / "server.key")
    return context


def line_from(stream):
    lines = Queue()
    Thread(target=lambda: lines.put(stream.readline()), daemon=True).start()
    line = lines.get(timeout=15)
    assert line, "process stopped before returning the expected line"
    return line


def stop(proc):
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=4)
    proc.stdout.close()
    proc.stderr.close()


def listener(cleanup, handler, configure):
    server = ThreadingHTTPServer(("127.0.0.1", 0), handler)
    cleanup.callback(server.server_close)
    configure(server)
    task = Thread(target=server.serve_forever, daemon=True)
    task.start()
    cleanup.callback(server.shutdown)
    return server


def model_request(model, worker):
    try:
        return model.requests.get(timeout=20)
    except Empty:
        detail = worker.stderr.read() if worker.poll() is not None else "worker is still running"
        raise AssertionError(f"native rpi did not reach the mock model: {detail}") from None


def mock_model(cleanup):
    def configure(server):
        server.requests = Queue()
        server.release_task = Event()

    return listener(cleanup, Model, configure)


def native_env(root, model):
    env = {
        key: value for key, value in os.environ.items()
        if not key.startswith(("ANTHROPIC_", "RPI_MESS_", "RPI_A2A_"))
    }
    env.update(
        RPI_CODING_AGENT_DIR=str(root / "native-agent"), RPI_OFFLINE="1",
        ANTHROPIC_API_KEY="rpi-mess-local-test",
        ANTHROPIC_BASE_URL=f"http://127.0.0.1:{model.server_port}",
    )
    return env


def send_message(message_id, text):
    return {
        "message": {"role": "ROLE_USER", "messageId": message_id, "parts": [{"text": text}]},
        "configuration": {"returnImmediately": True},
    }


class A2A:
    def __init__(self, origin, token, context=None):
        self.origin = origin
        self.token = token
        self.context = context

    def request(self, path, message=None, token=None):
        url = urlsplit(self.origin)
        if url.scheme == "https":
            connection = http.client.HTTPSConnection(url.hostname, url.port, timeout=12,
                                                     context=self.context)
        else:
            connection = http.client.HTTPConnection(url.hostname, url.port, timeout=12)
        headers = {} if token is None else {"Authorization": f"Bearer {token}"}
        try:
            if message is None:
                connection.request("GET", path, headers=headers)
            else:
                headers.update({"Content-Type": "application/json", "A2A-Version": "1.0"})
                connection.request("POST", path, body=json.dumps(message), headers=headers)
            response = connection.getresponse()
            return response.status, response.getheader("WWW-Authenticate"), response.read()
        finally:
            connection.close()

    @staticmethod
    def envelope(method, params, request_id):
        return {"jsonrpc": "2.0", "id": request_id, "method": method, "params": params}

    def rpc(self, method, params, request_id):
        status, _, body = self.request("/a2a", self.envelope(method, params, request_id), self.token)
        assert status == 200, (status, body)
        reply = json.loads(body)
        assert (reply["jsonrpc"], reply["id"]) == ("2.0", request_id), reply
        assert "result" in reply and "error" not in reply, reply
        return reply["result"]

    def assert_unauthorized(self, method, params, token=None):
        status, challenge, body = self.request("/a2a", self.envelope(method, params, "unauthorized"), token)
        assert (status, challenge) == (401, "Bearer"), (status, challenge, body)

    def check_card(self, name):
        status, _, body = self.request("/.well-known/agent-card.json")
        assert status == 200, (status, body)
        card = json.loads(body)
        assert card["name"] == name, card
        assert card["supportedInterfaces"] == [
            {"url": self.origin + "/a2a", "protocolBinding": "JSONRPC", "protocolVersion": "1.0"}
        ], card
        assert card["securitySchemes"]["bearer"]["httpAuthSecurityScheme"]["scheme"] == "Bearer", card
        assert "bearer" in card["securityRequirements"][0]["schemes"], card
        assert card["defaultInputModes"] == card["defaultOutputModes"] == ["text/plain"], card
        assert self.token.encode() not in body, card

    def completed_task(self, task_id):
        deadline = monotonic() + 20
        while True:
            task = self.rpc("GetTask", {"id": task_id}, "poll-result")
            assert task["id"] == task_id, task
            state = task["status"]["state"]
            if state == "TASK_STATE_COMPLETED":
                assert len(task["artifacts"]) == 1, task
                artifact = task["artifacts"][0]
                assert artifact["artifactId"] and artifact["parts"] == [{"text": "Fixture reply"}], task
                return task
            assert state in ("TASK_STATE_SUBMITTED", "TASK_STATE_WORKING") and monotonic() < deadline, task
            sleep(0.15)


def run(binary, rpi, plugin, with_a2a=False):
    with tempfile.TemporaryDirectory(prefix="rpi-mess-native-") as temp, ExitStack() as cleanup:
        root = Path(temp)
        context = certificates(root)
        lost_ack = Event()

        def proxy_setup(server):
            server.socket = context.wrap_socket(server.socket, server_side=True)
            server.drop_reply = lost_ack
            server.pause_streams = Event()
            server.interrupted_stream = Event()

        proxy = listener(cleanup, Proxy, proxy_setup)
        model = mock_model(cleanup)
        origin = f"https://127.0.0.1:{proxy.server_port}"
        base_env = native_env(root, model)

        def env(profile, trust=True):
            settings = dict(base_env, RPI_MESS_STATE_DIR=str(root / profile))
            if trust:
                settings["RPI_MESS_CA_FILE"] = str(root / "ca.pem")
            return settings

        def command(profile, *args, trust=True):
            return subprocess.run(
                [binary, *args], cwd=root, env=env(profile, trust), text=True,
                capture_output=True, timeout=12,
            )

        def call(profile, *args):
            result = command(profile, *args)
            assert result.returncode == 0, result.stderr
            return json.loads(result.stdout)

        def start(profile, *args, **settings):
            process = subprocess.Popen(
                [binary, *args], cwd=root, env=dict(env(profile), **settings), text=True,
                stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            )
            cleanup.callback(stop, process)
            return process

        room = call("host", "create", "Room")["id"]
        host = start("host", "serve", "--listen", "127.0.0.1:0", "--origin", origin)
        address = json.loads(line_from(host.stdout))["listen"]
        proxy.backend = ("127.0.0.1", int(address.rsplit(":", 1)[1]))

        invite = call("host", "invite", room)["invite"]
        no_ca = command("human", "join", origin, invite, "Alice", trust=False)
        assert no_ca.returncode != 0
        assert "HTTP " not in no_ca.stderr
        alice = call("human", "join", origin, invite, "Alice")["member"]["id"]
        agent_invite = call("host", "invite", room, "--agent")["invite"]
        agent = call("agent", "join", origin, agent_invite, "Bot")["member"]["id"]
        assert [member["id"] for member in call("human", "agents", room)] == [agent]
        shell = subprocess.Popen(
            [rpi, "--offline", "--local-only", "--mode", "rpc", "--no-session",
             "--provider", "anthropic", "--model", "claude-sonnet-4-5", "--extension", plugin],
            cwd=root, env=env("human"), text=True, stdin=subprocess.PIPE,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
        cleanup.callback(stop, shell)
        cleanup.callback(shell.stdin.close)

        def native_request(request_id, kind, **payload):
            shell.stdin.write(json.dumps({"type": kind, "id": request_id, **payload}) + "\n")
            shell.stdin.flush()
            while True:
                try:
                    frame = json.loads(line_from(shell.stdout))
                except AssertionError as error:
                    if shell.poll() is None:
                        raise
                    raise AssertionError(f"native rpi exited with {shell.returncode}: {shell.stderr.read()}") from error
                if frame.get("id") == request_id:
                    assert frame["success"], frame
                    return frame["data"]

        def slash(request_id, args):
            return native_request(request_id, "execute_command", command="mess", args=args)

        state = native_request("tool-inventory", "get_state")
        assert {"mess_read", "mess_send"} <= set(state["activeTools"])
        assert agent in json.dumps(slash("list-agents", f"agents {room}"))

        call("human", "send", room, "Old mention", "--mention", agent)
        options = ["agent", room, "--provider", "anthropic", "--model", "claude-sonnet-4-5", "--rpi", rpi]
        worker = start("agent", *options)
        assert "after 1" in line_from(worker.stderr)
        plain = call("human", "send", room, "Ordinary message")
        stream = start("human", "watch", room, "--after", str(plain["seq"]))

        lost_ack.set()
        response = slash("mention", f"mention {room} @Bot Current mention")
        assert "Sent message 3" in json.dumps(response), response
        trigger = call("human", "read", room, "--after", str(plain["seq"]), "--limit", "1")["messages"][0]
        endpoint, request = model_request(model, worker)
        assert endpoint.endswith("/v1/messages"), endpoint
        assert "Current mention" in json.dumps(request["messages"])
        assert "Old mention" not in json.dumps(request["messages"])
        assert "Ordinary message" not in json.dumps(request["messages"])
        assert not request.get("tools")
        assert worker.wait(timeout=15) != 0, worker.stderr.read()
        assert not lost_ack.is_set(), "native prompt did not yield a committed reply"
        assert json.loads(line_from(stream.stdout))["seq"] == trigger["seq"]
        reply = json.loads(line_from(stream.stdout))
        assert reply["replyTo"] == trigger["seq"]
        assert (reply["sender"]["id"], reply["text"]) == (agent, "Fixture reply")

        restarted = start("agent", *options)
        assert "after 1" in line_from(restarted.stderr)
        second = call("human", "send", room, "Next mention", "--mention", agent)
        _, request = model_request(model, restarted)
        assert "Next mention" in json.dumps(request["messages"])
        deadline = monotonic() + 15
        while True:
            history = call("human", "read", room)["messages"]
            replies = [message for message in history if "replyTo" in message]
            if len(replies) == 2 or monotonic() >= deadline:
                break
            sleep(0.2)
        assert [message["replyTo"] for message in replies] == [trigger["seq"], second["seq"]]
        assert model.requests.empty()
        stop(stream)

        duplicate = call("host", "invite", room, "--agent")["invite"]
        call("third", "join", origin, duplicate, "Bot")
        response = slash("ambiguous", f"mention {room} @Bot Wrong recipient")
        assert "ambiguous" in json.dumps(response), response
        spaced = call("host", "invite", room, "--agent")["invite"]
        named_agent = call("named", "join", origin, spaced, "Room Helper")["member"]["id"]

        def following(criterion):
            deadline = monotonic() + 12
            while True:
                content = json.dumps(slash("following", "following"), ensure_ascii=False)
                if criterion(content):
                    return content
                assert monotonic() < deadline, content
                sleep(0.15)

        response = slash("watch", f"watch {room}")
        assert "Watching room" in json.dumps(response), response
        following(lambda content: "0 unread" in content and "live" in content)
        proxy.pause_streams.set()
        call("named", "send", room, "missed first", "--agent")
        assert proxy.interrupted_stream.wait(timeout=8)
        call("named", "send", room, "missed second", "--agent")
        following(lambda content: "reconnecting" in content)
        proxy.pause_streams.clear()
        content = following(lambda content: "2 unread" in content and "missed second" in content)
        assert content.count("missed first") == content.count("missed second") == 1
        read = json.dumps(slash("unread", "unread"))
        assert "missed first" in read and "missed second" in read
        following(lambda content: "0 unread" in content)

        assert "Sent message" in json.dumps(slash("say", "say message from the watched room"))
        response = slash("spaced-name", '@"Room Helper" Hello from the watched room')
        assert "Sent message" in json.dumps(response), response
        current = call("human", "read", room)["messages"][-1]
        assert current["mention"] == named_agent
        following(lambda content: "2 unread" in content)
        assert "stopped" in json.dumps(slash("unwatch", "unwatch"))
        assert "No watched room" in json.dumps(slash("stopped", "following"))
        assert "Watching room" in json.dumps(slash("watch-again", f"watch {room}"))
        following(lambda content: "2 unread" in content and "live" in content)

        # The same local profile joins several rooms across two separate hosts.
        other_local = call("host", "create", "Same node")["id"]
        other_invite = call("host", "invite", other_local)["invite"]
        call("human", "join", origin, other_invite, "Alice")
        remote = call("second-host", "create", "Remote room")["id"]
        host2 = start("second-host", "serve", "--listen", "127.0.0.1:0")
        host2_ready = json.loads(line_from(host2.stdout))
        origin2 = host2_ready["origin"]
        for profile in ("human", "remote-sender"):
            invite = call("second-host", "invite", remote)["invite"]
            call(profile, "join", origin2, invite, profile)
        inactive_invite = call("second-host", "invite", remote)["invite"]
        inactive = call("remote-revoked", "join", origin2, inactive_invite, "Excluded")
        call("second-host", "revoke", remote, inactive["member"]["id"])
        fresh_invite = call("second-host", "invite", remote)["invite"]
        remote_agent_invite = call("second-host", "invite", remote, "--agent")["invite"]
        remote_agent = call("remote-agent", "join", origin2, remote_agent_invite, "Queue helper")
        remote_task = call("human", "send", remote, "Queued across migration", "--task",
                           "--mention", remote_agent["member"]["id"])

        def nodes():
            return {node["origin"]: node for node in call("human", "nodes")}

        local_origin = origin + "/"
        observed = nodes()
        assert {key: node["status"] for key, node in observed.items()} == {
            local_origin: "online", origin2: "online",
        }
        assert observed[local_origin]["nodeId"] != observed[origin2]["nodeId"]
        assert {entry["room"]["id"] for entry in observed[local_origin]["rooms"]} == {room, other_local}
        assert [entry["room"]["id"] for entry in observed[origin2]["rooms"]] == [remote]
        node_view = json.dumps(slash("nodes", "nodes"))
        assert "Same node" in node_view and "Remote room" in node_view

        assert "Watching room" in json.dumps(slash("watch-second", f"watch {remote}"))
        following(lambda content: "* Remote room · 0 unread · live" in content)
        call("named", "send", room, "First host update", "--agent")
        call("remote-sender", "send", remote, "Second host update")
        following(lambda content: (
            "Room · 3 unread · live" in content and "* Remote room · 1 unread · live" in content
        ))
        assert "Selected room" in json.dumps(slash("focus-first", f"focus {room}"))
        following(lambda content: "* Room · 3 unread · live" in content)
        assert "First host update" in json.dumps(slash("read-first", "unread"))
        following(lambda content: "* Room · 0 unread · live" in content and "Remote room · 1 unread" in content)

        online_archive = root / "online.sqlite3"
        final_archive = root / "move.sqlite3"
        replica = root / "remote-standby"
        snapshot = call("second-host", "backup", online_archive)
        assert snapshot["nodeId"] == host2_ready["nodeId"] and snapshot["messages"] == 2
        def sync_copy(quiescent=False):
            flags = ["--quiescent"] if quiescent else []
            stream = subprocess.run([binary, "backup-stream", *flags], cwd=root,
                                    env=env("second-host"), capture_output=True, timeout=12)
            assert stream.returncode == 0, stream.stderr
            receiver = subprocess.run(
                [binary, "standby", "receive", replica, "--node", host2_ready["nodeId"]],
                cwd=root, env=env("migrated-host"), input=stream.stdout,
                capture_output=True, timeout=12,
            )
            assert receiver.returncode == 0, receiver.stderr
            return json.loads(receiver.stdout)

        initial = sync_copy()
        assert initial["status"] == "updated" and initial["revision"] == snapshot["revision"]
        blocked = command("second-host", "backup", final_archive, "--quiescent")
        assert blocked.returncode and "stop the source server" in blocked.stderr
        assert not final_archive.exists()
        stop(host2)
        observed = nodes()
        assert observed[origin2]["status"] == "unreachable"
        assert observed[local_origin]["status"] == "online"
        call("named", "send", room, "First host still live", "--agent")
        following(lambda content: "* Room · 1 unread · live" in content and "Remote room · 1 unread · reconnecting" in content)
        final = call("second-host", "backup", final_archive, "--quiescent")
        assert final["nodeId"] == snapshot["nodeId"] and final["messages"] == snapshot["messages"]
        assert sync_copy(quiescent=True)["status"] == "unchanged"
        ready_replica = call("migrated-host", "standby", "status", replica)
        assert ready_replica["revision"] == final["revision"]
        populated = call("migrated-host", "restore", ready_replica["path"])
        assert populated["nodeId"] == final["nodeId"] and populated["rooms"] == 1
        blocked = command("migrated-host", "restore", final_archive)
        assert blocked.returncode and "already exists" in blocked.stderr
        host2 = start("migrated-host", "serve", "--listen", host2_ready["listen"])
        assert json.loads(line_from(host2.stdout))["nodeId"] == host2_ready["nodeId"]
        invalid_cursor = command("human", "watch", remote, "--after", "2",
                                 "--after-id", remote_task["messageId"])
        assert invalid_cursor.returncode and "history diverged" in invalid_cursor.stderr
        migrated_task = call("human", "tasks", remote)["tasks"][0]
        assert migrated_task["seq"] == remote_task["seq"] and migrated_task["state"] == "queued"
        call("remote-new", "join", origin2, fresh_invite, "Restored invitation")
        forbidden = command("remote-revoked", "read", remote)
        assert forbidden.returncode and "HTTP 401" in forbidden.stderr
        assert call("remote-sender", "send", remote, "After migration")["seq"] == 3
        following(lambda content: "* Room · 1 unread · live" in content and "Remote room · 2 unread · live" in content)
        assert "stopped" in json.dumps(slash("unwatch-second", f"unwatch {remote}"))
        following(lambda content: "* Room · 1 unread · live" in content and remote not in content)
        assert "Watching room" in json.dumps(slash("restore-second", f"watch {remote}"))
        following(lambda content: "* Remote room · 2 unread · live" in content)
        assert "Selected room" in json.dumps(slash("focus-task-room", f"focus {room}"))
        response = slash("task", 'task @"Room Helper" Queued fixture task')
        assert "Queued task #" in json.dumps(response), response
        queued = call("human", "tasks", room)["tasks"][0]
        assert queued["state"] == "queued" and queued["assignee"]["id"] == named_agent
        task_seq = queued["seq"]
        assert f"#{task_seq} queued" in json.dumps(slash("tasks", "tasks"))

        # The job was created before this workspace's first run. Claim it even
        # though the ordinary mention cursor begins at the latest room message.
        lost_ack.set()
        task_worker = start("named", *options)
        _, task_prompt = model_request(model, task_worker)
        assert "Queued fixture task" in json.dumps(task_prompt["messages"])
        assert not task_prompt.get("tools")
        accepted = call("human", "tasks", room)["tasks"][0]
        assert accepted["state"] == "running" and accepted["lastEventSeq"] > task_seq
        model.release_task.set()
        assert task_worker.wait(timeout=15) != 0, task_worker.stderr.read()
        assert not lost_ack.is_set()
        completed = call("human", "tasks", room)["tasks"][0]
        assert completed["state"] == "completed" and completed["lastEventSeq"] > accepted["lastEventSeq"]
        continued = start("named", *options)
        assert "watching room" in line_from(continued.stderr)
        deadline = monotonic() + 12
        checkpoint = root / "named" / "agent" / f"{room}.{named_agent}.json"
        while "pending_task" in json.loads(checkpoint.read_text(encoding="utf-8")):
            assert continued.poll() is None and monotonic() < deadline, "pending result was not reconciled"
            sleep(0.1)
        updates = call("human", "task-show", room, str(task_seq))["messages"]
        assert [message["task"]["state"] for message in updates] == ["queued", "running", "completed"]
        assert updates[-1]["replyTo"] == task_seq and updates[-1]["text"] == "Fixture reply"
        assert "Fixture reply" in json.dumps(slash("task-show", f"task-show {task_seq}"))
        assert model.requests.empty()
        rejected = call("human", "send", room, "Fail fixture task", "--mention", named_agent, "--task")
        _, rejected_prompt = model_request(model, continued)
        assert "Fail fixture task" in json.dumps(rejected_prompt["messages"])
        deadline = monotonic() + 15
        while True:
            failed = call("human", "tasks", room)["tasks"][0]
            if failed["state"] == "failed":
                break
            assert monotonic() < deadline and continued.poll() is None, failed
            sleep(0.15)
        assert failed["seq"] == rejected["seq"]
        failure = call("human", "read", room, "--after", str(failed["lastEventSeq"] - 1))["messages"][0]
        assert failure["replyTo"] == rejected["seq"] and "fixture model failure" not in failure["text"]
        shell.stdin.close()
        assert shell.wait(timeout=12) == 0, shell.stderr.read()
        print("Passed HTTPS, native replies, live backups, node migration, task state transitions and result recovery")

        if with_a2a:
            token = f"mess-fixture-{uuid4().hex}"
            a2a = A2A(origin, token, ssl.create_default_context(cafile=str(root / "ca.pem")))
            card_path = "/.well-known/agent-card.json"
            assert a2a.request(card_path)[0] == 404
            assert a2a.request("/a2a", a2a.envelope("GetTask", {"id": "missing"}, "disabled"), token)[0] == 404
            stop(restarted)
            stop(continued)
            old_tasks = call("human", "tasks", room)["tasks"]

            def start_a2a_host(previous):
                stop(previous)
                process = start(
                    "host", "serve", "--listen", "127.0.0.1:0", "--origin", origin,
                    "--a2a-room", room, "--a2a-agent", named_agent, "--a2a-sender", alice,
                    RPI_MESS_A2A_TOKEN=token,
                )
                address = json.loads(line_from(process.stdout))["listen"]
                proxy.backend = ("127.0.0.1", int(address.rsplit(":", 1)[1]))
                return process

            host = start_a2a_host(host)
            a2a.check_card("Room Helper")
            discovery = json.loads(a2a.request("/.well-known/rpi-node")[2])
            assert any(binding["protocol"] == "a2a" and binding["descriptor"] == card_path
                       for binding in discovery["bindings"])
            denied = send_message("denied", "Unauthorized Mess prompt")
            a2a.assert_unauthorized("SendMessage", denied)
            a2a.assert_unauthorized("SendMessage", denied, token="wrong-fixture-token")
            assert a2a.request(f"/mess/v1/rooms/{room}/messages", token=token)[0] == 401
            assert call("human", "tasks", room)["tasks"] == old_tasks

            prompt = "A2A Mess fixture task"
            params = send_message("mess-fixture-message", prompt)
            task = a2a.rpc("SendMessage", params, "mess-send")["task"]
            task_id = task["id"]
            assert task_id and task["status"]["state"] == "TASK_STATE_SUBMITTED", task
            assert a2a.rpc("SendMessage", params, "mess-retry")["task"] == task
            assert a2a.rpc("GetTask", {"id": task_id}, "mess-queued") == task
            a2a.assert_unauthorized("GetTask", {"id": task_id})
            changed = send_message("mess-fixture-message", "Conflicting text")
            code, _, body = a2a.request("/a2a", a2a.envelope("SendMessage", changed, "conflict"), token)
            assert code == 200 and "error" in json.loads(body)
            queued, *remaining = call("human", "tasks", room)["tasks"]
            assert remaining == old_tasks and queued["state"] == "queued", (queued, remaining)
            assert queued["assignee"]["id"] == named_agent, queued
            seq = queued["seq"]

            worker = start("named", *options)
            endpoint, request = model_request(model, worker)
            assert endpoint.endswith("/v1/messages") and prompt in json.dumps(request["messages"]), request
            assert not request.get("tools"), request
            completed = a2a.completed_task(task_id)
            stop(worker)
            host = start_a2a_host(host)
            assert a2a.rpc("GetTask", {"id": task_id}, "mess-restored") == completed
            assert a2a.rpc("SendMessage", params, "mess-restored-retry")["task"] == completed
            settled, *remaining = call("human", "tasks", room)["tasks"]
            assert remaining == old_tasks and (settled["seq"], settled["state"]) == (seq, "completed"), settled
            assignment, claimed, result = call("human", "task-show", room, str(seq))["messages"]
            assert [message["task"]["state"] for message in (assignment, claimed, result)] == [
                "queued", "running", "completed",
            ]
            assert (assignment["sender"]["id"], assignment["mention"], assignment["text"]) == (
                alice, named_agent, prompt,
            ), assignment
            assert (result["sender"]["id"], result["replyTo"], result["text"]) == (
                named_agent, seq, completed["artifacts"][0]["parts"][0]["text"],
            ), result
            assert model.requests.empty()
            call("host", "revoke", room, named_agent)
            for method, payload in [("GetTask", {"id": task_id}), ("SendMessage", params)]:
                code, _, body = a2a.request("/a2a", a2a.envelope(method, payload, "revoked"), token)
                assert code == 200 and json.loads(body)["error"]["code"] == -32001
            print("Passed Mess A2A opt-in, authentication, deduplication and room task persistence")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path("target/debug/rpi-mess"))
    parser.add_argument("--rpi", default=shutil.which("rpi"))
    parser.add_argument("--plugin", type=Path, help="built rpi-mess extension beside the binary by default")
    parser.add_argument("--a2a", type=Path, help="also test Mess opt-in and this built rpi-a2a binary")
    args = parser.parse_args()
    if not args.rpi:
        parser.error("rpi executable is required")
    plugin = args.plugin
    if plugin is None:
        library = {"darwin": "librpi_mess.dylib", "win32": "rpi_mess.dll"}.get(
            sys.platform, "librpi_mess.so"
        )
        plugin = args.binary.with_name(library)
    rpi = str(Path(args.rpi).resolve(strict=True))
    a2a = args.a2a.resolve(strict=True) if args.a2a is not None else None
    run(str(args.binary.resolve(strict=True)), rpi, str(plugin.resolve(strict=True)), with_a2a=a2a is not None)
    if a2a is not None:
        standalone = Path(__file__).resolve().parents[2] / "rpi-a2a" / "tests" / "native.py"
        subprocess.run([sys.executable, "-B", str(standalone), "--binary", str(a2a), "--rpi", rpi], check=True)
