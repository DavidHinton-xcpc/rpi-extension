"""Verify slash commands in the standalone and locally installed RPC frontend."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import threading
from http.server import ThreadingHTTPServer

import installed_release
from pty_rpc import Model, Terminal, configure


def exercise(args, root, server, installed):
    version = subprocess.check_output([args.host, '--version'], text=True).split()[-1]
    env = configure(root, server.server_port, version)
    home = root / 'agent'
    if installed:
        installed_release.install(root, args.extension, args.installer_tests, env)
    plugins = home / 'extensions'
    plugins.mkdir(exist_ok=True)
    for plugin in (args.todo, args.workflow):
        shutil.copy2(plugin, plugins / plugin.name)
    todo = str(plugins / args.todo.name)
    workflow = str(plugins / args.workflow.name)
    policy = home / 'plugin-commands.json'
    policy.write_text(json.dumps([{'plugin': todo, 'prefix': 'todo-'}]))
    (home / 'plugin-services.json').write_text(json.dumps([
        {'from': workflow, 'to': todo, 'service': 'todo.create', 'version': 1}]))
    argv = [args.host] if installed else [args.tui, '--rpi', args.host]
    with Terminal(argv, root / 'project', env) as terminal:
        terminal.resize(96, 132)
        terminal.wait_for(b'(fixture) parity-model', timeout=45)
        terminal.wait_for(b'app=rpi-tui', visible=False, timeout=10)
        terminal.send(b'/workflow-todo task-1 Check the release\r')
        terminal.wait_for(b'Todo #0', timeout=12)
        terminal.send(b'/todo-')
        terminal.wait_screen('Show Todo #0 (pending)', timeout=8)
        terminal.send(b'0 st')
        terminal.wait_screen('status', timeout=8)
        terminal.send(b'\t')
        terminal.wait_screen('/todo-0 status', timeout=8)
        terminal.send(b'\r')
        terminal.wait_for(b'#0 pending', timeout=8)
        terminal.send(b'/help\r')
        terminal.wait_screen('Show Todo #0 (pending)', timeout=8)
        policy.unlink()
        terminal.send(b'/reload\r')
        terminal.wait_for(b'Reloaded', timeout=12)
        terminal.send(b'/todo-0 private-argument\r')
        terminal.wait_for(b'withdrawn', timeout=8)
        assert not server.prompts, 'a local command reached the provider'
        terminal.quit()
    print('PASS', 'installed' if installed else 'standalone', 'live commands, help, completions and withdrawal')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ('host', 'tui', 'todo', 'workflow', 'extension', 'installer-tests'):
        parser.add_argument('--' + key, required=True, type=lambda path: Path(path).resolve(strict=True))
    args = parser.parse_args()
    with ThreadingHTTPServer(('127.0.0.1', 0), Model) as server:
        server.prompts = []
        server.tree_requests = []
        server.echo_input = True
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            for installed in (False, True):
                with tempfile.TemporaryDirectory(prefix='rpi-') as tmp:
                    exercise(args, Path(tmp).resolve(), server, installed)
        finally:
            server.shutdown()
            thread.join(timeout=5)


if __name__ == '__main__':
    main()
