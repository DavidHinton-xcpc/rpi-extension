"""Offline CodeMode isolation test using the real QuickJS and MCP libraries."""
import argparse
import json
import os
from pathlib import Path
import queue
import subprocess
import sys
import tempfile
import threading
import time
from http.server import ThreadingHTTPServer

from live_native_smoke import Model

ECHO = 'mcp__demo__echo'
OLD = 'mcp__demo__old'


def exercise(root, provider, args):
    provider.requests, provider.plan = [], []
    workspace = root / 'project'
    workspace.mkdir()
    agent = root / 'agent'
    agent.mkdir()
    target = {'command': sys.executable,
              'args': [str(Path(__file__).resolve().with_name('live_native_smoke.py')), '--fixture', str(root)],
              'exposure': 'codemode', 'autoDiscover': args.automatic, 'toolPolicy': {'deny': ['denied']}}
    config = agent / 'mcp.json'
    servers = {'demo': target}
    if args.mixed:
        servers['lookup'] = dict(target, exposure='deferred', autoDiscover=False)
    config.write_text(json.dumps({'mcpServers': servers}))
    (agent / 'models.json').write_text(json.dumps({'providers': {'fixture': {
        'api': 'openai-completions', 'baseUrl': f'http://127.0.0.1:{provider.server_port}/v1',
        'apiKey': 'fixture', 'models': [{'id': 'local', 'name': 'local'}]}}}))
    env = dict(PATH=os.environ['PATH'], HOME=str(root), TMPDIR=str(root), RPI_CODING_AGENT_DIR=str(agent))
    if args.loadout:
        (agent / 'plugin-loadout.json').write_text(json.dumps([{'plugin': str(args.codemode), 'tool': 'codemode'}]))
    plugins = [str(args.adapter)] + ([] if args.missing else [str(args.codemode)])
    cmd = [args.runtime, '--mode', 'rpc', '--provider', 'fixture', '--model', 'local']
    if args.exact:
        profile = root / 'resources.json'
        profile.write_text(json.dumps({'version': 1, 'extensions': plugins, 'tools': {'mode': 'default'}}))
        cmd += ['--resource-config', profile, '--session-id', 'code-test']
    else:
        cmd += ['--no-session', '--no-approve', '--local-only', '--no-skills', '--no-context-files', '--no-prompt-templates']
        for plugin in plugins:
            cmd += ['--extension', plugin]
        if args.restricted:
            cmd += ['--tools', f'mcp_list,codemode,{ECHO}']
    with subprocess.Popen(cmd, cwd=workspace, env=env, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        responses = queue.Queue()

        def collect():
            for line in proc.stdout:
                responses.put(json.loads(line))
            responses.put(None)

        def rpc(kind, *, withdraw=None, **fields):
            key = str(time.monotonic_ns())
            print(json.dumps(dict(type=kind, id=key, **fields)), file=proc.stdin, flush=True)
            if withdraw:
                wait_for(lambda: (root / 'child-started').exists(), bool)
                print(json.dumps(dict(type='set_live_tool_access', id='withdraw', **withdraw)),
                      file=proc.stdin, flush=True)
            done, response = kind != 'prompt', None
            deadline = time.monotonic() + 15
            while not done or response is None:
                item = responses.get(timeout=max(0, deadline - time.monotonic()))
                assert item, kind
                if item.get('id') == 'withdraw':
                    assert item['success'] and not item['data']['requests'][0]['allowed'], item
                    (root / 'hold-child').unlink()
                elif item.get('id') == key:
                    assert item['success'], item
                    response = item
                elif item['type'] == 'agent_settled':
                    done = True
            return response.get('data')

        def invoke(name, params):
            start = len(provider.requests)
            provider.plan.append((name, params))
            rpc('prompt', message='local fixture')
            requests = provider.requests[start:]
            assert len(requests) == 2, (name, len(requests))
            for request in requests:
                names = [tool['function']['name'] for tool in request.get('tools', [])]
                assert not any(n.startswith('mcp__') for n in names), names
                if not args.mixed:
                    assert 'tool_search' not in names, names
            return requests[-1]['messages'][-1]['content']

        def wait_for(read, check):
            deadline = time.monotonic() + 10
            while True:
                result = read()
                if check(result):
                    return result
                assert time.monotonic() < deadline, result
                time.sleep(.05)

        def catalog():
            return rpc('get_available_tools', includeMetadata=True, liveOnly=True)['catalog']

        def list_tools():
            text = invoke('codemode', {'action': 'list', 'limit': 128})
            assert text.startswith('{'), text
            return sorted(t['name'] for t in json.loads(text)['tools'] if t['name'].startswith('mcp__'))

        def call(code):
            text = invoke('codemode', {'code': code})
            assert text.startswith('{'), text
            return json.loads(text)

        threading.Thread(target=collect, daemon=True).start()
        try:
            ready = responses.get(timeout=12)
            assert ready['type'] == 'ready'
            if not args.automatic:
                invoke('mcp_list', {'server': 'demo'})
            if args.missing and args.automatic:
                time.sleep(1.6)
                assert not (root / 'starts').exists() and not catalog()
            else:
                if args.exact:
                    scope = {k: ready['resourceState'][k] for k in ('sessionId', 'hostId')}
                    access = wait_for(lambda: rpc('get_live_tool_access', **scope), lambda s: len(s['requests']) == 2)
                    assert not list_tools() and not catalog()
                    change = dict(ownerId=access['requests'][0]['ownerId'], expectedRevision=access['revision'], names=[ECHO], allow=True)
                    receipt = rpc('set_live_tool_access', change=change, **scope)
                    if not args.automatic:
                        invoke('mcp_list', {'server': 'demo'})
                expected = [ECHO] if args.exact or args.restricted else [ECHO, OLD]
                items = wait_for(catalog, lambda rows: sorted(t['name'] for t in rows) == expected)
                assert all(t['exposure'] == 'codemode' and t['codeModeCallable'] != args.missing
                           and not t['searchable'] for t in items), items
                assert 'not found' in invoke(ECHO, {'first': 'guessed'})
                if not args.missing:
                    declarations = [t['function'] for t in provider.requests[-2]['tools']]
                    description = next(t['description'] for t in declarations if t['name'] == 'codemode')
                    assert (ECHO in description) == args.loadout, description
                    assert (OLD in description) == (args.loadout and OLD in expected), description
                    assert 'mcp__demo__denied' not in description, description
                assert not (root / 'calls').exists()
                if not args.missing:
                    if args.mixed:
                        invoke('mcp_list', {'server': 'lookup'})
                        wait_for(catalog, lambda rows: any(t['searchable'] for t in rows))
                        found = invoke('tool_search', {'query': ECHO})
                        assert json.loads(found)['matches'] == [], found
                    assert list_tools() == expected
                    assert call('return await tools.mcp__demo__echo({});')['status'] == 'error'
                    assert call("return await tools.call('mcp__demo__denied', {});")['status'] == 'error'
                    assert not (root / 'calls').exists()
                    code = """const a=await tools.mcp__demo__echo({first:'one'});
                        const b=await tools.call('mcp__demo__echo',{first:a.content[0].text});
                        return [a.content[0].text,b.content[0].text];"""
                    if args.structured:
                        (root / 'structured').touch()
                        code = """const a = await tools.mcp__demo__echo({first:'one'});
                            const b = await tools.call('mcp__demo__echo', {first:a.structuredContent.received});
                            return [a.content[0].text, b.structuredContent.received];"""
                    summary = call(code)
                    expected_output = ['called echo', 'one' if args.structured else 'called echo']
                    assert summary['status'] == 'completed' and summary['result'] == expected_output, summary
                    assert len(summary['calls']) == 2
                    if args.exact:
                        change.update(expectedRevision=receipt['revision'], allow=False)
                        # The first child was accepted. Its sibling must not start from the
                        # program's cached catalog after revocation has been acknowledged.
                        (root / 'hold-child').touch()
                        provider.plan.append(('codemode', {'code': code}))
                        rpc('prompt', message='revoke between calls', withdraw=dict(change=change, **scope))
                        assert not (root / 'hold-child').exists()
                        response = json.loads(provider.requests[-1]['messages'][-1]['content'])
                        assert response['status'] == 'error', response
                        assert not list_tools()
                    else:
                        rpc('set_active_tools', tools=['codemode', 'mcp_list'])
                        assert not list_tools()
                        rpc('set_active_tools', tools=[ECHO, 'mcp_list'])
                        assert not any(t['codeModeCallable'] for t in catalog())
                        assert 'not found' in invoke(ECHO, {'first': 'disabled'})
                        rpc('set_active_tools', tools=[])
                        assert list_tools() == expected
                        target['toolPolicy']['deny'].append('echo')
                        config.write_text(json.dumps({'mcpServers': {'demo': target}}))
                    assert call("return await tools.call('mcp__demo__echo',{first:'denied'});")['status'] == 'error'
                    expected_calls = [
                        {'name': 'echo', 'arguments': {'first': 'one'}},
                        {'name': 'echo', 'arguments': {'first': expected_output[1]}}]
                    if args.exact:
                        expected_calls.append({'name': 'echo', 'arguments': {'first': 'one'}})
                    assert [json.loads(line) for line in (root / 'calls').read_text().splitlines()] == expected_calls
            rpc('stop')
            assert proc.wait(timeout=10) == 0
            print('PASS CodeMode', 'exact', args.exact, 'automatic', args.automatic,
                  'restricted', args.restricted, 'missing', args.missing, 'mixed', args.mixed)
        finally:
            if proc.poll() is None:
                proc.kill()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ['runtime', 'adapter', 'codemode']:
        parser.add_argument(key, type=lambda p: Path(p).resolve(strict=True))
    modes = parser.add_mutually_exclusive_group()
    for key in ('exact', 'restricted', 'missing', 'mixed'):
        modes.add_argument('--' + key, action='store_true')
    parser.add_argument('--structured', action='store_true', help='require native structured result support')
    parser.add_argument('--automatic', action='store_true')
    parser.add_argument('--loadout', action='store_true', help='grant the CodeMode loadout preview')
    with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(('127.0.0.1', 0), Model) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            exercise(Path(tmp).resolve(), server, parser.parse_args())
        finally:
            server.shutdown()
