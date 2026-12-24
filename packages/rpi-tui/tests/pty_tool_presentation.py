"""Render data-only tool labels through direct and locally installed terminal frontends."""
import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import threading

import installed_release
from pty_rpc import Terminal, configure


class Provider(BaseHTTPRequestHandler):
    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        self.server.requests.append(request)
        if len(self.server.requests) == 1:
            delta = {'role': 'assistant', 'tool_calls': [{'index': 0, 'id': 'fixture', 'type': 'function',
                     'function': {'name': 'echo', 'arguments': json.dumps({'text': 'presentation'})}}]}
            reason = 'tool_calls'
        else:
            delta, reason = {'role': 'assistant', 'content': 'Presentation complete'}, 'stop'
        frame = {'id': 'fixture', 'object': 'chat.completion.chunk', 'model': 'parity-model',
                 'choices': [{'index': 0, 'delta': delta, 'finish_reason': reason}]}
        data = ('data: ' + json.dumps(frame) + '\n\ndata: [DONE]\n\n').encode()
        self.send_response(200)
        self.send_header('Content-Type', 'text/event-stream')
        self.send_header('Content-Length', str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def exercise(root, server, args, installed):
    server.requests = []
    version = subprocess.check_output([args.host, '--version'], text=True).split()[-1]
    env = configure(root, server.server_port, version)
    env.update(RPI_PLUGIN_STUB_DORMANT='1', RPI_PLUGIN_STUB_BLOCKS='1', RPI_PLUGIN_STUB_TOOL_CONTRACT='1', RPI_PLUGIN_STUB_LAZY_TOOLS='0')
    if installed:
        installed_release.install(root, args.extension, args.installer_tests, env)
        cmd = [args.host]
    else:
        cmd = [args.tui, '--rpi', args.host, '--registry', root / 'registry.json']
    extensions = root / 'agent/extensions'
    extensions.mkdir(exist_ok=True)
    shutil.copy2(args.stub, extensions / args.stub.name)
    with Terminal(cmd, root / 'project', env) as terminal:
        terminal.wait_for(b'(fixture) parity-model', timeout=45)
        terminal.send(b'/tools filter\r')
        terminal.wait_screen('[x] read', timeout=10)
        terminal.send(b'echo')
        terminal.wait_screen('[ ] echo', timeout=10)
        terminal.send(b'\r')
        terminal.wait_screen('[x] echo', timeout=10)
        terminal.send(b'\x03')
        terminal.send(b'run the echo fixture\r')
        terminal.wait_settled(offset=0, timeout=25)
        terminal.wait_screen('Presentation complete', timeout=10)
        if not args.selection_only:
            terminal.wait_screen('Echo reply', timeout=8)
            terminal.wait_screen('echo', timeout=5)
            terminal.wait_screen('Fixture summary', timeout=5)
            terminal.wait_screen('75%', timeout=5)
            terminal.wait_screen('a.rs', timeout=5)
        terminal.quit()
    assert len(server.requests) == 2
    assert 'echo' in [t['function']['name'] for t in server.requests[0]['tools']]
    assert not any('x-rpi-renderer' in json.dumps(r) or 'Echo reply' in json.dumps(r) for r in server.requests)
    assert 'echo: presentation' in str(server.requests[-1]['messages'][-1])
    print('PASS', 'installed rpi' if installed else 'rpi-tui',
          'tool selection' if args.selection_only else 'tool selection and presentation')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('host', 'stub', 'tui', 'extension', 'installer-tests'):
        parser.add_argument('--' + name, type=lambda p: Path(p).resolve(strict=True), required=True)
    parser.add_argument('--selection-only', action='store_true',
                        help='Verify activation and execution on hosts without presentation blocks')
    args = parser.parse_args()
    with ThreadingHTTPServer(('127.0.0.1', 0), Provider) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            for installed in (False, True):
                with tempfile.TemporaryDirectory(prefix='rpi-') as tmp:
                    exercise(Path(tmp).resolve(), server, args, installed)
        finally:
            server.shutdown()
            thread.join(timeout=5)
