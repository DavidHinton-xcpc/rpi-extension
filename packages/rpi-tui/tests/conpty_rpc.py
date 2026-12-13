#!/usr/bin/env python3
"""Run the standalone and plugin RPC TUI in real Windows ConPTYs.

Requires Windows ConPTY and an already-installed pywinpty. The model is served
on loopback and each entry point runs with a separate temporary agent home.
"""

import argparse
import ctypes
from ctypes import wintypes
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import queue
import re
import subprocess
import sys
import tempfile
import threading
import time


INITIAL_SIZE = (28, 62)  # rows, columns
WIDE_SIZE = (34, 116)
MODEL = "(fixture) conpty-model"
PROMPT = "ConPTY Unicode 输入 café"
REPLY = "ConPTY loopback reply fits on one rendered row after the smoke fixture makes the terminal window wider."
ALT_ON = "\x1b[?1049h"
ALT_OFF = "\x1b[?1049l"
PASTE_ON = "\x1b[?2004h"
PASTE_OFF = "\x1b[?2004l"
CONTROL = re.compile(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b\[[0-?]*[ -/]*[@-~]")
SGR = re.compile(r"\x1b\[[0-9;:]*m")
QUERY = re.compile(r"\x1b\[(6n|5n|18t|c|>c)")
QUERY_SUFFIX = re.compile(r"\x1b(?:\[[0-9;>?]*)?\Z")
MAX_OUTPUT = 1024 * 1024


def conpty_class():
    if sys.platform != "win32":
        raise RuntimeError("this smoke fixture requires Windows ConPTY")
    try:
        from winpty import PtyProcess
    except (ImportError, OSError) as error:
        raise RuntimeError("an installed, loadable pywinpty is required") from error

    class PollingPtyProcess(PtyProcess):
        # Follow native resource_tui.py and bypass pywinpty's socket bridge.
        def __init__(self, pty):
            self.pty, self.pid = pty, pty.pid
            self.closed = False
            self.delayafterterminate = self.delayafterclose = 0.1

        def read(self):
            value = self.pty.read(blocking=False)
            if not value and self.pty.iseof():
                raise EOFError
            return value

        def close(self, force=False):
            if self.closed:
                return
            if self.pty.isalive() and not self.terminate(force):
                raise OSError("owned ConPTY frontend could not be terminated")
            self.closed = True
            self.pty = None  # release the native ConPTY and its pipes

    return PollingPtyProcess


class ProcessEntry(ctypes.Structure):
    _fields_ = [
        ("size", wintypes.DWORD), ("usage", wintypes.DWORD), ("pid", wintypes.DWORD),
        ("heap", ctypes.c_size_t), ("module", wintypes.DWORD), ("threads", wintypes.DWORD),
        ("parent", wintypes.DWORD), ("priority", wintypes.LONG), ("flags", wintypes.DWORD),
        ("executable", wintypes.WCHAR * 260),
    ]


class Windows:
    def __init__(self):
        import _winapi

        self.api = _winapi
        self.kernel = ctypes.WinDLL("kernel32", use_last_error=True)
        handle, dword, boolean = wintypes.HANDLE, wintypes.DWORD, wintypes.BOOL
        signatures = {
            "CreateToolhelp32Snapshot": (handle, [dword, dword]),
            "Process32FirstW": (boolean, [handle, ctypes.POINTER(ProcessEntry)]),
            "Process32NextW": (boolean, [handle, ctypes.POINTER(ProcessEntry)]),
            "QueryFullProcessImageNameW": (boolean, [handle, dword, wintypes.LPWSTR, ctypes.POINTER(dword)]),
            "GetProcessTimes": (boolean, [handle] + [ctypes.POINTER(wintypes.FILETIME)] * 4),
            "GetSystemTimePreciseAsFileTime": (None, [ctypes.POINTER(wintypes.FILETIME)]),
            "OpenThread": (handle, [dword, boolean, dword]),
            "CancelSynchronousIo": (boolean, [handle]),
        }
        for name, (restype, argtypes) in signatures.items():
            function = getattr(self.kernel, name)
            function.restype, function.argtypes = restype, argtypes

    def open_process(self, pid):
        # SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE
        return self.api.OpenProcess(0x100000 | 0x1000 | 0x1, False, pid)

    def exited(self, handle, milliseconds=0):
        return self.api.WaitForSingleObject(handle, milliseconds) == self.api.WAIT_OBJECT_0

    def terminate(self, handle):
        if self.exited(handle):
            return
        try:
            self.api.TerminateProcess(handle, 1)
        except OSError:
            if not self.exited(handle):
                raise
        if not self.exited(handle, 5000):
            raise RuntimeError("owned process did not exit after termination")

    @staticmethod
    def ticks(value):
        return (value.dwHighDateTime << 32) | value.dwLowDateTime

    def creation_time(self, handle):
        times = [wintypes.FILETIME() for _ in range(4)]
        if not self.kernel.GetProcessTimes(handle, *(ctypes.byref(value) for value in times)):
            raise ctypes.WinError(ctypes.get_last_error())
        return self.ticks(times[0])

    def rpc_child(self, frontend, frontend_pid, expected):
        # Bound child creation by the held parent and the start of this snapshot
        # so stale parent PIDs and recycled child PIDs cannot claim ownership.
        earliest = self.creation_time(frontend)
        snapshot_time = wintypes.FILETIME()
        self.kernel.GetSystemTimePreciseAsFileTime(ctypes.byref(snapshot_time))
        latest = self.ticks(snapshot_time)
        snapshot = self.kernel.CreateToolhelp32Snapshot(2, 0)  # TH32CS_SNAPPROCESS
        if snapshot == wintypes.HANDLE(-1).value:
            raise ctypes.WinError(ctypes.get_last_error())
        try:
            entry = ProcessEntry()
            entry.size = ctypes.sizeof(entry)
            success = self.kernel.Process32FirstW(snapshot, ctypes.byref(entry))
            while success:
                if entry.parent == frontend_pid and entry.executable.casefold() == expected.name.casefold():
                    child = self.open_rpc_child(entry.pid, expected, earliest, latest)
                    if child is not None:
                        return child
                success = self.kernel.Process32NextW(snapshot, ctypes.byref(entry))
            if ctypes.get_last_error() != 18:  # ERROR_NO_MORE_FILES
                raise ctypes.WinError(ctypes.get_last_error())
            return None
        finally:
            self.api.CloseHandle(snapshot)

    def open_rpc_child(self, pid, expected, earliest, latest):
        try:
            child = self.open_process(pid)
        except OSError as error:
            if error.winerror == 87:  # ERROR_INVALID_PARAMETER, candidate disappeared
                return None
            raise
        keep = False
        try:
            if not earliest <= self.creation_time(child) < latest or self.exited(child):
                return None
            image, length = ctypes.create_unicode_buffer(32768), wintypes.DWORD(32768)
            if not self.kernel.QueryFullProcessImageNameW(child, 0, image, ctypes.byref(length)):
                raise ctypes.WinError(ctypes.get_last_error())
            if not Path(image.value).samefile(expected):
                raise RuntimeError(f"unexpected native RPC child image {image.value!r}")
            keep = True
            return child
        finally:
            if not keep:
                self.api.CloseHandle(child)

    def cancel_io(self, thread):
        handle = self.kernel.OpenThread(1, False, thread.native_id)  # THREAD_TERMINATE
        if handle:
            try:
                if thread.is_alive():
                    self.kernel.CancelSynchronousIo(handle)
            finally:
                self.api.CloseHandle(handle)


class Terminal:
    def __init__(self, process_class, windows, command, project, env, host):
        self.windows, self.host = windows, host
        self.process = process_class.spawn(
            [str(arg) for arg in command], cwd=str(project), env=env,
            dimensions=INITIAL_SIZE, backend=0,  # Backend.ConPTY
        )
        self.frontend = self.child = None
        self.rows, self.cols = INITIAL_SIZE
        self.output = ""
        self.read_error = None
        self.stop = threading.Event()
        self.queries = queue.Queue(maxsize=16)
        self.worker = None
        self.reader = threading.Thread(target=self.read_output, name="conpty-reader", daemon=True)

    def __enter__(self):
        try:
            self.frontend = self.windows.open_process(self.process.pid)
            self.reader.start()
        except BaseException:
            self.__exit__(*sys.exc_info())
            raise
        return self

    def read_output(self):
        suffix = ""
        try:
            while not self.stop.is_set():
                text = self.process.read()
                if not text:
                    self.stop.wait(0.01)
                    continue
                if len(self.output) + len(text) > MAX_OUTPUT:
                    raise RuntimeError("ConPTY output exceeded the smoke fixture limit")
                self.output += text
                pending = suffix + text
                for match in QUERY.finditer(pending):
                    self.queries.put_nowait(match[1])
                partial = QUERY_SUFFIX.search(pending)
                suffix = partial[0] if partial else ""
        except EOFError:
            pass
        except Exception as error:
            if not self.stop.is_set():
                self.read_error = error

    def call(self, description, action, timeout=8):
        errors = []

        def run():
            try:
                action()
            except Exception as error:
                errors.append(error)

        self.worker = threading.Thread(target=run, name=description, daemon=True)
        self.worker.start()
        self.worker.join(timeout=timeout)
        if self.worker.is_alive():
            raise RuntimeError(f"{description} timed out")
        if errors:
            raise RuntimeError(f"{description} failed: {errors[0]}") from errors[0]

    def send(self, text, timeout=8):
        def write():
            written = self.process.write(text)
            if written is not None and written != len(text.encode("utf-8")):
                raise OSError(f"partial write of {written} bytes")

        self.call("ConPTY write", write, timeout)

    def resize(self, rows, cols):
        self.call("ConPTY resize", lambda: self.process.setwinsize(rows, cols))
        self.rows, self.cols = rows, cols

    def answer_queries(self, timeout):
        replies = {"6n": "\x1b[1;1R", "5n": "\x1b[0n", "18t": f"\x1b[8;{self.rows};{self.cols}t",
                   "c": "\x1b[?1;2c", ">c": "\x1b[>0;0;0c"}
        pending = []
        for _ in range(self.queries.maxsize):
            try:
                pending.append(replies[self.queries.get_nowait()])
            except queue.Empty:
                break
        if pending:
            self.send("".join(pending), timeout)

    def wait_for(self, description, condition, timeout, *, during_exit=False):
        deadline = time.monotonic() + timeout
        while True:
            exited = self.windows.exited(self.frontend)
            read_error = self.read_error
            if read_error is not None and not (during_exit and isinstance(read_error, OSError)):
                raise RuntimeError(f"ConPTY read failed: {read_error}") from read_error
            if (not exited or during_exit) and condition():
                return
            remaining = deadline - time.monotonic()
            if (exited and not during_exit) or remaining <= 0:
                tail = CONTROL.sub("", self.output)[-1200:]
                state = self.windows.api.GetExitCodeProcess(self.frontend) if exited else "running"
                raise AssertionError(f"missing {description} (frontend {state}): {tail!r}")
            if not exited:
                self.answer_queries(min(8, remaining))
            time.sleep(0.02)

    def wait_text(self, text, offset=0, timeout=30, *, strip=CONTROL, during_exit=False):
        self.wait_for(repr(text), lambda: text in strip.sub("", self.output[offset:]), timeout,
                      during_exit=during_exit)

    def find_child(self):
        if self.child is None:
            self.child = self.windows.rpc_child(self.frontend, self.process.pid, self.host)
        return self.child is not None

    def quit(self):
        offset = len(self.output)
        self.send("/quit\r")
        self.wait_for("frontend exit", lambda: self.windows.exited(self.frontend), 25, during_exit=True)
        code = self.windows.api.GetExitCodeProcess(self.frontend)
        if code != 0:
            raise AssertionError(f"/quit exited with {code}: {CONTROL.sub('', self.output)[-1200:]!r}")
        self.wait_for("alternate screen exit", lambda: ALT_OFF in self.output[offset:], 5, during_exit=True)
        # ConPTY can consume mode changes. Check the paste reset when it exposed the enable.
        if PASTE_ON in self.output[:offset] and PASTE_OFF not in self.output[offset:]:
            self.wait_for("bracketed paste reset", lambda: PASTE_OFF in self.output[offset:], 5, during_exit=True)
        if self.child is not None and not self.windows.exited(self.child, 5000):
            raise AssertionError("native RPC child survived frontend shutdown")

    def __exit__(self, _type, error, _traceback):
        failures = []

        def cleanup(action, *args):
            try:
                action(*args)
            except Exception as failure:
                failures.append(str(failure))

        def join_io(thread):
            if thread is not None and thread.is_alive():
                thread.join(timeout=0.2)
                if thread.is_alive():
                    cleanup(self.windows.cancel_io, thread)
                    thread.join(timeout=3)
                if thread.is_alive():
                    failures.append(f"thread leaked: {thread.name}")

        if self.frontend is not None:
            cleanup(self.windows.terminate, self.frontend)
            if self.child is None:
                # The frontend handle keeps its PID owned during failed-startup cleanup.
                cleanup(self.find_child)
        if self.child is not None:
            cleanup(self.windows.terminate, self.child)
        self.stop.set()
        join_io(self.reader)
        join_io(self.worker)
        if not self.reader.is_alive() and (self.worker is None or not self.worker.is_alive()):
            cleanup(self.call, "ConPTY close", lambda: self.process.close(force=True))
            join_io(self.worker)
        for handle in (self.child, self.frontend):
            if handle is not None:
                cleanup(self.windows.api.CloseHandle, handle)
        if failures:
            raise RuntimeError("cleanup failed: " + "; ".join(failures)) from error


class Model(BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def do_POST(self):
        try:
            if self.path != "/v1/chat/completions":
                raise ValueError(f"unexpected model path {self.path!r}")
            length = int(self.headers["Content-Length"])
            if not 0 < length <= 1024 * 1024:
                raise ValueError(f"unexpected model request size {length}")
            request = json.loads(self.rfile.read(length))
            user = next(message for message in reversed(request["messages"]) if message["role"] == "user")
            content = user["content"]
            if isinstance(content, list):
                content = "".join(part.get("text", "") for part in content)
            self.server.prompts.append(content)
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            for delta, reason in (({"content": REPLY}, None), ({}, "stop")):
                frame = {"choices": [{"index": 0, "delta": delta, "finish_reason": reason}]}
                self.wfile.write(f"data: {json.dumps(frame)}\n\n".encode())
            self.wfile.write(b"data: [DONE]\n\n")
        except (KeyError, OSError, StopIteration, TypeError, ValueError) as error:
            self.server.error = str(error)


class LoopbackModel(HTTPServer):
    def __init__(self):
        super().__init__(("127.0.0.1", 0), Model)
        self.prompts = []
        self.error = None

    def get_request(self):
        connection, address = super().get_request()
        connection.settimeout(4)
        return connection, address


def configure(root, port):
    for name in ("agent", "home", "appdata", "localappdata", "tmp", "project", "sessions"):
        (root / name).mkdir(parents=True)
    agent, home, project = (root / name for name in ("agent", "home", "project"))
    files = {
        "auth.json": {},
        "models.json": {"providers": {"fixture": {
            "api": "openai-completions", "baseUrl": f"http://127.0.0.1:{port}/v1",
            "apiKey": "conpty-loopback-placeholder",
            "models": [{"id": "conpty-model", "contextWindow": 32768, "maxTokens": 256}],
        }}},
        "settings.json": {"defaultProvider": "fixture", "defaultModel": "conpty-model",
                          "defaultThinkingLevel": "off", "retry": {"enabled": False}},
    }
    for name, data in files.items():
        (agent / name).write_text(json.dumps(data), encoding="utf-8")
    allowed = {"SYSTEMROOT", "WINDIR", "COMSPEC", "PATH", "PATHEXT", "SYSTEMDRIVE"}
    env = {key: value for key, value in os.environ.items() if key.upper() in allowed}
    env.update(HOME=str(home), USERPROFILE=str(home), APPDATA=str(root / "appdata"),
               LOCALAPPDATA=str(root / "localappdata"), TEMP=str(root / "tmp"), TMP=str(root / "tmp"),
               RPI_CODING_AGENT_DIR=str(agent), RPI_OFFLINE="1", NO_PROXY="127.0.0.1", NO_COLOR="1",
               TERM="xterm-256color")
    return project, env


def decline_project_trust(host, project, env):
    # Let the native host write the decision under its canonical workspace key.
    try:
        receipt = subprocess.run([host, "trust", "no"], cwd=project, env=env,
                                 stdin=subprocess.DEVNULL, capture_output=True,
                                 check=True, timeout=20)
        trust = json.loads(receipt.stdout)
    except (subprocess.SubprocessError, ValueError) as error:
        raise RuntimeError(f"native trust setup failed: {error}") from error
    if trust != {"trusted": False}:
        raise RuntimeError(f"unexpected native trust receipt: {trust!r}")


def verify(label, command, host, root, server, process_class, windows, ask_user):
    project, env = configure(root, server.server_port)
    decline_project_trust(host, project, env)
    command += ["--local-only", "--offline", "--no-approve", "--no-context-files", "--no-skills",
                "--no-prompt-templates", "--no-builtin-tools", "--session-dir", root / "sessions"]
    command += ["--extension", ask_user] if ask_user else ["--no-tools"]
    start = len(server.prompts)
    with Terminal(process_class, windows, command, project, env, host) as terminal:
        terminal.wait_for("live native RPC child", terminal.find_child, 75)
        terminal.wait_text(MODEL, timeout=75)
        terminal.wait_text("/help")
        if ALT_ON not in terminal.output:
            raise AssertionError("ConPTY did not enter the alternate screen")
        terminal.send(PROMPT + "\r")
        terminal.wait_text("terminal window wider.")
        if server.error or server.prompts[start:] != [PROMPT]:
            raise AssertionError(f"loopback model input differed: {server.prompts[start:]!r}, {server.error!r}")
        if REPLY in SGR.sub("", terminal.output):
            raise AssertionError("reply failed to wrap at the initial terminal width")
        offset = len(terminal.output)
        terminal.resize(*WIDE_SIZE)
        terminal.wait_text(REPLY, offset, strip=SGR)
        # A single console write supplies unbracketed key records, including
        # interior Returns. A later, separately typed Return submits the draft.
        lines = [f"pasted row {row} 输入" for row in range(8)]
        terminal.send("\r".join(lines))
        time.sleep(0.35)
        assert server.prompts[start:] == [PROMPT], "multiline paste submitted before Enter"
        terminal.send("\r")
        terminal.wait_for("one multiline model request", lambda: len(server.prompts) >= start + 2, 30)
        assert server.prompts[start:] == [PROMPT, "\n".join(lines)], server.prompts[start:]
        terminal.quit()
    print(f"PASS {label}: Unicode and multiline input, model reply, resize reflow, screen restore and RPC child exit", flush=True)


def verify_installed(host, library, installer_tests, root, server, process_class, windows):
    import installed_release
    project, env = configure(root, server.server_port)
    decline_project_trust(host, project, env)
    installed = installed_release.install(root, library, installer_tests, env)
    settings = root / "agent/settings.json"
    sessions = root / "sessions"
    settings.write_text(json.dumps(dict(json.loads(settings.read_text()), sessionDir=str(sessions))))
    start = len(server.prompts)
    for args in ([], ["--continue"]):
        with Terminal(process_class, windows, [host, *args], project, env, host) as terminal:
            terminal.wait_for("installed frontend RPC child", terminal.find_child, 75)
            terminal.wait_text(MODEL, timeout=75)
            if not args:
                terminal.send(PROMPT + "\r")
            terminal.wait_text("terminal window wider.")
            terminal.quit()
    assert server.prompts[start:] == [PROMPT]
    assert len([p for p in sessions.rglob("*.jsonl") if not p.name.endswith(".progress.jsonl")]) == 1
    installed_release.uninstall(root, host, project, env)
    assert not installed.exists()
    with Terminal(process_class, windows, [host, "--no-session"], project, env, host) as terminal:
        terminal.wait_text("interactive TUI", timeout=60)
        terminal.quit()
    print("PASS installed Windows frontend, plain rpi, same journal restore and uninstall", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tui", required=True, type=Path, help="built Windows rpi-tui.exe")
    parser.add_argument("--host", required=True, type=Path, help="built Windows native rpi.exe")
    parser.add_argument("--extension", required=True, type=Path, help="built Windows TUI DLL")
    parser.add_argument("--ask-user", type=Path, help="optional built Windows ask-user DLL to load")
    parser.add_argument("--installer-tests", type=Path, help="also exercise installation, plain rpi and uninstall")
    args = parser.parse_args()
    try:
        process_class = conpty_class()
    except RuntimeError as error:
        parser.error(str(error))
    for name in ("tui", "host", "extension", "ask_user"):
        value = getattr(args, name)
        if value is not None:
            if not value.is_file():
                parser.error(f"--{name.replace('_', '-')}: file does not exist: {value}")
            setattr(args, name, value.resolve())

    windows = Windows()
    with tempfile.TemporaryDirectory(prefix="rpi-conpty-") as directory, LoopbackModel() as server:
        worker = threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True)
        worker.start()
        root = Path(directory).resolve()
        try:
            verify("standalone", [args.tui, "--rpi", args.host], args.host,
                   root / "standalone", server, process_class, windows, args.ask_user)
            verify("plugin", [args.host, "--extension", args.extension, "--tui"], args.host,
                   root / "plugin", server, process_class, windows, args.ask_user)
            if args.installer_tests:
                verify_installed(args.host, args.extension, args.installer_tests.resolve(), root / "installed", server, process_class, windows)
        finally:
            server.shutdown()
            worker.join(timeout=5)
            if worker.is_alive():
                raise RuntimeError("loopback model worker did not stop")


if __name__ == "__main__":
    try:
        main()
    except (AssertionError, OSError, RuntimeError) as error:
        sys.exit(f"FAIL {error}")
