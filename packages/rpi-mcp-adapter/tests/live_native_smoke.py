"""Exercise a real native host and live adapter with loopback model and stdio MCP fixtures."""
import argparse
import json
import os
from pathlib import Path
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import queue
import subprocess
import sys
import tempfile
import threading
import time


def fixture(root):
    def send(frame):
        print(json.dumps(dict(jsonrpc='2.0', **frame)), flush=True)

    def notify():
        while not (root / 'change').exists():
            time.sleep(.02)
        send({'method': 'notifications/tools/list_changed'})
        while not (root / 'disconnect').exists():
            time.sleep(.02)
        os._exit(0)

    threading.Thread(target=notify, daemon=True).start()
    for line in sys.stdin:
        req = json.loads(line)
        if 'id' not in req:
            continue
        if req['method'] == 'initialize':
            (root / 'launch-cwd').write_text(str(Path.cwd()))
            with (root / 'starts').open('a') as log:
                print(os.getpid(), file=log)
            while (root / 'hold-discovery').exists():
                time.sleep(.02)
            if (root / 'unavailable').exists():
                return
            if (root / 'stalled').exists():
                time.sleep(60)
                return
            result = {'protocolVersion': '2025-06-18', 'capabilities': {'tools': {'listChanged': True}},
                      'serverInfo': {'name': 'fixture', 'version': '1'}}
        elif req['method'] == 'tools/list':
            if (root / 'stall-refresh').exists():
                (root / 'refresh-started').touch()
                time.sleep(60)
                return
            changed = (root / 'change').exists()
            names = ['echo', 'new' if changed else 'old', 'denied']
            key = 'second' if changed else 'first'
            result = {'tools': [{'name': name, 'description': 'Echo a string', 'inputSchema': {
                'type': 'object', 'additionalProperties': False, 'required': [key],
                'properties': {key: {'type': 'string'}}}} for name in names]}
        elif req['method'] == 'tools/call':
            with (root / 'calls').open('a') as log:
                print(json.dumps(req['params']), file=log)
            if (root / 'hold-child').exists():
                (root / 'child-started').touch()
                deadline = time.monotonic() + 12
                while (root / 'hold-child').exists():
                    assert time.monotonic() < deadline
                    time.sleep(.02)
            if (root / 'fail-after-call').exists():
                (root / 'fail-after-call').unlink()
                return
            result = {'content': [{'type': 'text', 'text': 'called ' + req['params']['name']}]}
            if (root / 'structured').exists():
                result['structuredContent'] = {'received': req['params']['arguments']['first']}

        else:
            raise AssertionError(req['method'])
        send({'id': req['id'], 'result': result})


class Model(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        req = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        self.server.requests.append(req)
        delta, reason = {'role': 'assistant', 'content': 'ok'}, 'stop'
        if self.server.plan:
            name, args = self.server.plan.pop()
            delta = {'role': 'assistant', 'tool_calls': [{'index': 0, 'type': 'function',
                     'id': 'call_' + str(len(self.server.requests)),
                     'function': {'name': name, 'arguments': json.dumps(args)}}]}
            reason = 'tool_calls'
        frame = {'id': 'f', 'object': 'chat.completion.chunk', 'model': 'local',
                 'choices': [{'index': 0, 'delta': delta, 'finish_reason': reason}]}
        body = ('data: ' + json.dumps(frame) + '\n\ndata: [DONE]\n\n').encode()
        self.send_response(200)
        self.send_header('Content-Type', 'text/event-stream')
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def run(root, server, runtime, plugin, legacy, restricted, deferred, exact, automatic, project_trust, pending_codemode=None, loadout=False):
    server.requests, server.plan = [], []
    threading.Thread(target=server.serve_forever, daemon=True).start()
    agent = root / 'agent'
    agent.mkdir()
    target = {'command': sys.executable, 'args': [str(Path(__file__).resolve()), '--fixture', str(root)],
              'exposure': 'deferred' if deferred else 'direct', 'toolPolicy': {'deny': ['denied']}}
    config = agent / 'mcp.json'
    config.write_text(json.dumps({'mcpServers': {'demo': target, 'fixed': {k: v for k, v in target.items() if k != 'exposure'}}}))
    (agent / 'models.json').write_text(json.dumps({'providers': {'fixture': {
        'api': 'openai-completions', 'baseUrl': f'http://127.0.0.1:{server.server_port}/v1',
        'apiKey': 'fixture', 'models': [{'id': 'local', 'name': 'local'}]}}}))
    env = dict(PATH=os.environ['PATH'], HOME=str(root), TMPDIR=str(root), RPI_CODING_AGENT_DIR=str(agent))
    cmd = [runtime, '--mode', 'rpc', '--local-only', '--no-session', '--no-context-files', '--no-skills',
           '--no-prompt-templates', '--no-approve', '--extension', plugin, '--provider', 'fixture', '--model', 'local']
    if exact:
        profile = root / 'resources.json'
        profile.write_text(json.dumps({'version': 1, 'extensions': [str(plugin)], 'tools': {'mode': 'default'}}))
        cmd = [runtime, '--mode', 'rpc', '--resource-config', profile, '--session-id', 'review-fixture',
               '--provider', 'fixture', '--model', 'local']
    if restricted:
        cmd += ['--tools', 'mcp_list,mcp_call']
    cwd = root
    if automatic:
        cwd = root / 'project'
        (cwd / '.rpi').mkdir(parents=True)
        if project_trust:
            config = cwd / '.rpi' / 'mcp.json'
            cmd.remove('--no-approve')
            if project_trust == 'approved':
                cmd.append('--approve')
        if pending_codemode:
            cmd += ['--extension', pending_codemode]
            if loadout:
                (agent / 'plugin-loadout.json').write_text(json.dumps([{'plugin': str(pending_codemode), 'tool': 'codemode'}]))
            target['exposure'] = 'codemode'
            (root / 'hold-discovery').touch()
        target['autoDiscover'] = True
        def update(**changes):
            target.update(changes)
            tmp = config.with_suffix('.next')
            tmp.write_text(json.dumps({'mcpServers': {
                'demo': target, 'off': dict(target, enabled=False),
                'hidden': dict(target, exposure='hidden'), 'manual': dict(target, autoDiscover=False)}}))
            tmp.replace(config)
        update()
        if restricted:
            cmd[-1] = 'read'
    with subprocess.Popen(cmd, cwd=cwd, env=env, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        frames = queue.Queue()
        def collect():
            for line in proc.stdout:
                frames.put(json.loads(line))
        threading.Thread(target=collect, daemon=True).start()

        def command(kind, *, success=True, **args):
            key = str(time.monotonic_ns())
            print(json.dumps(dict(type=kind, id=key, **args)), file=proc.stdin, flush=True)
            done, response = kind != 'prompt', None
            deadline = time.monotonic() + 12
            while not done or response is None:
                msg = frames.get(timeout=max(0, deadline - time.monotonic()))
                if msg.get('id') == key:
                    assert msg['success'] == success, msg
                    response = msg
                elif msg['type'] == 'agent_settled':
                    done = True
            return response.get('data')

        def tools(expected):
            deadline = time.monotonic() + 5
            while True:
                names = command('get_available_tools')['effectiveActiveTools']
                actual = sorted(n for n in names if n.startswith('mcp__'))
                if actual == expected:
                    return
                assert time.monotonic() < deadline, (actual, expected)
                time.sleep(.04)

        def prompt(name, args):
            start = len(server.requests)
            server.plan.append((name, args))
            command('prompt', message='run fixture')
            assert len(server.requests) == start + 2, len(server.requests)
            return server.requests[start], server.requests[-1]['messages'][-1]['content']

        def model_tools(request):
            return {t['function']['name']: t['function'] for t in request.get('tools', [])}

        def discovered(name, args):
            if not deferred:
                return prompt(name, args)
            start = len(server.requests)
            server.plan.extend([(name, args), ('tool_search', {'query': name, 'limit': 1})])
            command('prompt', message='search then run')
            before, loaded, result = server.requests[start:]
            initial = model_tools(before)
            assert 'tool_search' in initial and not any(n.startswith('mcp__') for n in initial), list(initial)
            assert [n for n in model_tools(loaded) if n.startswith('mcp__')] == [name]
            return loaded, result['messages'][-1]['content']

        def required(req):
            fn = next(t['function'] for t in req['tools'] if t['function']['name'] == 'mcp__demo__echo')
            return fn['parameters']['required']

        try:
            ready = frames.get(timeout=10)
            assert ready['type'] == 'ready'
            if automatic:
                def starts():
                    path = root / 'starts'
                    return path.read_text().splitlines() if path.exists() else []

                def wait_for(predicate):
                    deadline = time.monotonic() + 10
                    while not predicate():
                        assert time.monotonic() < deadline, starts()
                        time.sleep(.05)

                echo, old = 'mcp__demo__echo', 'mcp__demo__old'
                if pending_codemode:
                    wait_for(starts)
                    request, listing = prompt('codemode', {'action': 'list'})
                    if loadout:
                        assert 'mcp__demo is connecting' in model_tools(request)['codemode']['description']
                    page = json.loads(listing)
                    pending, = page['pendingNamespaces']
                    assert pending['namespace']['name'] == 'mcp__demo', pending
                    assert pending['namespace']['aliases'] == ['demo'] and pending['status'] == 'connecting'
                    assert not any(t['name'].startswith('mcp__') for t in page['tools'])
                    code = """const key = ['mcp','demo','echo'].join('__');
                        const r = await tools[key]({first:'pending'});
                        return [r.content[0].text, tools.describeNamespace('demo').name,
                                tools.list().some(t => t.name === key)];"""
                    # An unrelated script must not wait for the stalled adapter.
                    _, result = prompt('codemode', {'code': '/* mcp__demo__echo */ return 7', 'timeoutMs': 800})
                    assert json.loads(result)['result'] == 7, result
                    _, result = prompt('codemode', {'code': code, 'timeoutMs': 160})
                    assert json.loads(result)['status'] == 'timed_out' or 'timeout' in result, result
                    server.plan.append(('codemode', {'code': code}))
                    print(json.dumps({'type': 'prompt', 'id': 'waiting', 'message': 'cancel discovery wait'}),
                          file=proc.stdin, flush=True)
                    while frames.get(timeout=5)['type'] != 'tool_execution_start':
                        pass
                    time.sleep(.15)
                    started = time.monotonic()
                    print(json.dumps({'type': 'abort', 'id': 'cancel'}), file=proc.stdin, flush=True)
                    settled = aborted = False
                    while not (settled and aborted):
                        event = frames.get(timeout=3)
                        settled |= event['type'] == 'agent_settled'
                        if event.get('id') == 'cancel':
                            assert event['success'], event
                            aborted = True
                    assert time.monotonic() - started < 3
                    assert not (root / 'calls').exists()
                    (root / 'unavailable').touch()
                    release = threading.Timer(.5, (root / 'hold-discovery').unlink)
                    release.start()
                    _, result = prompt('codemode', {'code': code})
                    release.join()
                    assert 'namespace mcp__demo: failed' in result, result
                    (root / 'hold-discovery').touch()
                    (root / 'unavailable').unlink()
                    wait_for(lambda: len(starts()) >= 2)
                    _, listing = prompt('codemode', {'action': 'list'})
                    retry, = json.loads(listing)['pendingNamespaces']
                    assert retry['generation'] > pending['generation'], retry
                    release = threading.Timer(.6, (root / 'hold-discovery').unlink)
                    release.start()
                    # Search by alias while connecting, then invoke without a second wait.
                    lookup = """const found = await searchTools('echo', {namespace:'demo',limit:1});
                        const ns = await describeNamespace('demo');
                        const text = await api('demo.echo');
                        if (found[0].name !== 'mcp__demo__echo' || !ns.tools.includes(found[0].name)
                            || !text.includes('mcp__demo__echo') || !(await describeTool(found[0].name)))
                            throw Error('lookup did not observe the publication');
"""
                    before, result = prompt('codemode', {'code': lookup + code})
                    release.join()
                    assert echo not in model_tools(before)
                    assert json.loads(result)['result'] == ['called echo', 'mcp__demo', True], result
                    request, listing = prompt('codemode', {'action': 'list'})
                    if loadout:
                        description = model_tools(request)['codemode']['description']
                        assert 'is connecting' not in description and echo in description, description
                    page = json.loads(listing)
                    assert not page.get('pendingNamespaces'), page
                    tool = next(t for t in page['tools'] if t['name'] == echo)
                    assert tool['namespace'] == pending['namespace'], tool
                    assert len((root / 'calls').read_text().splitlines()) == 1
                    (root / 'hold-discovery').touch()
                    n = len(starts())
                    command('reload_resources')
                    tools([])
                    # A reloaded adapter starts its monitor at the next AgentStart.
                    command('prompt', message='start the refreshed session')
                    wait_for(lambda: len(starts()) > n)
                    _, listing = prompt('codemode', {'action': 'list'})
                    page = json.loads(listing)
                    assert len(page['pendingNamespaces']) == 1 and not any(
                        t['name'].startswith('mcp__') for t in page['tools']), page
                    assert len((root / 'calls').read_text().splitlines()) == 1
                    command('stop')
                    assert proc.wait(timeout=10) == 0
                    print('PASS pending discovery, timeout, failed, retry, same-invocation CodeMode call and reload')
                    return
                if project_trust == 'approved':
                    tools([echo, old])
                    assert len(starts()) == 1 and not server.requests
                    assert Path((root / 'launch-cwd').read_text()).samefile(cwd)
                elif restricted or legacy or project_trust == 'ambient':
                    time.sleep(1.6)
                    tools([])
                    assert not starts(), starts()
                elif exact:
                    state = command('get_resource_state')
                    scope = dict(hostId=state['hostId'], sessionId=state['sessionId'])
                    get = lambda: command('get_live_tool_access', **scope)
                    wait_for(lambda: len(get()['requests']) == 2)
                    tools([])
                    review = get()
                    change = dict(expectedRevision=review['revision'], ownerId=review['requests'][0]['ownerId'],
                                  names=[echo], allow=True)
                    granted = command('set_live_tool_access', change=change, **scope)
                    tools([echo])
                    assert get()['requests'][0]['registered']
                    _, result = discovered(echo, {'first': 'reviewed'})
                    assert result == 'called echo'
                    command('set_live_tool_access', change=dict(change, expectedRevision=granted['revision'], allow=False), **scope)
                    time.sleep(1.4)
                    tools([])
                    assert len(starts()) == 1
                else:
                    tools([echo, old])
                    assert not server.requests and len(starts()) == 1, starts()
                    assert Path((root / 'launch-cwd').read_text()).samefile(agent)
                    (root / 'fail-after-call').touch()
                    (root / 'unavailable').touch()
                    _, result = discovered(echo, {'first': 'once'})
                    assert result != 'called echo', result
                    tools([])
                    wait_for(lambda: len(starts()) >= 2)
                    (root / 'unavailable').unlink()
                    wait_for(lambda: len(starts()) >= 3)
                    tools([echo, old])
                    assert len((root / 'calls').read_text().splitlines()) == 1
                    _, result = discovered(old, {'first': 'restored'})
                    assert result == 'called old', result
                    count = len(starts())
                    update(toolPolicy={'deny': ['old', 'denied']})
                    tools([echo])
                    assert len(starts()) == count
                    update(autoDiscover=False)
                    tools([])
                    update(autoDiscover=True)
                    tools([echo])
                    update(enabled=False)
                    tools([])
                    update(enabled=True, exposure='deferred' if not deferred else 'direct')
                    tools([echo])
                    wait_for(lambda: len(starts()) > count)
                    deferred = not deferred
                    _, result = discovered(echo, {'first': 'switched'})
                    assert result == 'called echo', result
                    config.write_text('{broken')
                    tools([])
                    update()
                    tools([echo])
                    config.unlink()
                    tools([])
                    update()
                    tools([echo])
                    prompt('mcp_list', {'server': 'demo', 'action': 'close'})
                    tools([])
                    count = len(starts())
                    time.sleep(2.2)
                    assert len(starts()) == count
                    tools([])
                    prompt('mcp_list', {'server': 'demo'})
                    tools([echo])
                    assert len((root / 'calls').read_text().splitlines()) == 3
                    # Explicit discovery still launches in the workspace.
                    assert Path((root / 'launch-cwd').read_text()).samefile(cwd)
                    (root / 'stall-refresh').touch()
                    (root / 'change').touch()
                    wait_for(lambda: (root / 'refresh-started').exists())
                    start = time.monotonic()
                    update(autoDiscover=False)
                    tools([])
                    assert time.monotonic() - start < 3, 'withdrawal waited for network timeout'
                    (root / 'stalled').touch()
                    count = len(starts())
                    update(autoDiscover=True, env={'CATALOG_GENERATION': 'last'})
                    wait_for(lambda: len(starts()) > count)
                command('stop')
                assert proc.wait(timeout=8) == 0
                print('PASS automatic', 'project', project_trust, 'exact', exact, 'restricted', restricted, 'legacy', legacy)
                return
            prompt('mcp_list', {'server': 'fixed'})
            tools([])
            prompt('mcp_list', {'server': 'demo'})
            if exact:
                tools([])
                state = command('get_resource_state')
                assert state['liveToolReview'] and state['hostId'] == ready['resourceState']['hostId']
                scope = dict(hostId=state['hostId'], sessionId=state['sessionId'])
                access = command('get_live_tool_access', **scope)
                names = [item['name'] for item in access['requests']]
                assert names == ['mcp__demo__echo', 'mcp__demo__old'], access
                assert all(not r['allowed'] and not r['registered'] for r in access['requests'])
                first = access['requests'][0]
                assert first['extensionIndex'] == 0 and state['loadedExtensions'][0]['path'] == str(plugin)
                change = dict(expectedRevision=access['revision'], ownerId=first['ownerId'], names=[names[0]], allow=True)
                for invalid in (dict(scope, hostId='stale'), dict(scope, sessionId='other')):
                    command('set_live_tool_access', success=False, change=change, **invalid)
                for invalid in (dict(change, ownerId=0), dict(change, names=['read']), dict(change, names=['unseen'])):
                    command('set_live_tool_access', success=False, change=invalid, **scope)
                command('set_active_tools', success=False, tools=['read'])
                granted = command('set_live_tool_access', change=change, **scope)
                command('set_live_tool_access', success=False, change=change, **scope)
                tools([])
                prompt('mcp_list', {'server': 'demo'})
                tools(names[:1])
                assert names[0] in command('get_resource_state')['modelEffectiveTools']
                _, result = discovered(names[0], {'first': 'permitted'})
                assert result == 'called echo', result
                revoke = dict(change, expectedRevision=granted['revision'], allow=False)
                removed = command('set_live_tool_access', change=revoke, **scope)
                tools([])
                assert names[0] not in command('get_resource_state')['modelEffectiveTools']
                _, error = prompt(names[0], {'first': 'revoked'})
                assert 'not found' in error and len((root / 'calls').read_text().splitlines()) == 1
                command('set_live_tool_access', change=dict(change, expectedRevision=removed['revision']), **scope)
                prompt('mcp_list', {'server': 'demo'})
                tools(names[:1])
                _, result = discovered(names[0], {'first': 'again'})
                assert result == 'called echo'
                command('stop')
                assert proc.wait(timeout=10) == 0
                print('PASS exact', target['exposure'], 'default denial, owner, stale grants, subset, revoke and regrant')
                return
            if legacy or restricted:
                tools([])
                _, result = prompt('mcp_call', {'server': 'demo', 'tool': 'echo', 'arguments': {'first': 'fixed'}})
                assert result == 'called echo', result
                tools([])
                command('stop')
                assert proc.wait(timeout=10) == 0
                print('PASS fixed dispatcher on legacy or restricted host')
                return
            tools(['mcp__demo__echo', 'mcp__demo__old'])
            assert 'catalog' not in command('get_available_tools')
            catalog = command('get_available_tools', includeMetadata=True, liveOnly=True)['catalog']
            assert sorted(t['name'] for t in catalog) == ['mcp__demo__echo', 'mcp__demo__old']
            assert all(t['source'] == 'live' and t['active'] and t['defaultActive']
                       and t['exposure'] == target['exposure'] and t['searchable'] == deferred
                       and 'parameters' not in t for t in catalog)
            if deferred:
                before, error = prompt('mcp__demo__echo', {'first': 'not loaded'})
                assert 'not found' in error and not (root / 'calls').exists(), error
                assert 'mcp__demo__echo' not in model_tools(before)
                _, miss = prompt('tool_search', {'query': 'denied'})
                assert json.loads(miss)['matches'] == []
                command('set_active_tools', tools=['mcp_list', 'tool_search', 'mcp__demo__old'])
                _, hidden = prompt('tool_search', {'query': 'mcp__demo__echo'})
                assert json.loads(hidden)['matches'] == []
                command('set_active_tools', tools=['mcp_list', 'mcp__demo__echo'])
                state = command('get_available_tools', includeMetadata=True, liveOnly=True)
                assert not any(t['searchable'] for t in state['catalog'])
                before, error = prompt('mcp__demo__echo', {'first': 'search disabled'})
                assert 'not found' in error and 'tool_search' not in model_tools(before)
                assert 'mcp__demo__echo' not in model_tools(before) and not (root / 'calls').exists()
                command('set_active_tools', tools=[])
            first, result = discovered('mcp__demo__echo', {'first': 'hello'})
            assert required(first) == ['first'] and result == 'called echo', result
            (root / 'change').touch()
            tools(['mcp__demo__echo', 'mcp__demo__new'])
            second, result = discovered('mcp__demo__new', {'second': 'world'})
            assert model_tools(second)['mcp__demo__new']['parameters']['required'] == ['second']
            assert result == 'called new', result
            updated = command('get_available_tools', includeMetadata=True, liveOnly=True, includeSchemas=True)['catalog']
            assert all(t['parameters']['required'] == ['second'] for t in updated)
            target['toolPolicy']['deny'].append('echo')
            config.write_text(json.dumps({'mcpServers': {'demo': target}}))
            _, result = discovered('mcp__demo__echo', {'second': 'blocked'})
            assert 'denied by toolPolicy' in result, result
            tools(['mcp__demo__new'])
            prompt('mcp_list', {'server': 'demo', 'action': 'close'})
            tools([])
            prompt('mcp_list', {'server': 'demo'})
            tools(['mcp__demo__new'])
            (root / 'disconnect').touch()
            tools([])
            assert [json.loads(line) for line in (root / 'calls').read_text().splitlines()] == [
                {'name': 'echo', 'arguments': {'first': 'hello'}},
                {'name': 'new', 'arguments': {'second': 'world'}}]
            command('stop')
            assert proc.wait(timeout=10) == 0
            print('PASS', target['exposure'], 'discovery, idle list_changed, schema replacement, policy, routing and close')
        finally:
            if proc.poll() is None:
                proc.kill()
            server.shutdown()


if __name__ == '__main__':
    if sys.argv[1:2] == ['--fixture']:
        fixture(Path(sys.argv[2]))
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument('runtime', type=Path)
        parser.add_argument('plugin', type=Path)
        parser.add_argument('--legacy', action='store_true')
        parser.add_argument('--restricted', action='store_true')
        parser.add_argument('--deferred', action='store_true')
        parser.add_argument('--exact', action='store_true')
        parser.add_argument('--automatic', action='store_true')
        parser.add_argument('--pending-codemode', type=Path)
        parser.add_argument('--loadout', action='store_true')
        parser.add_argument('--project-trust', choices=('approved', 'ambient'))
        args = parser.parse_args()
        if args.project_trust and (not args.automatic or args.exact):
            parser.error('--project-trust requires --automatic without --exact')
        with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(('127.0.0.1', 0), Model) as http:
            run(Path(tmp).resolve(), http, args.runtime.resolve(strict=True), args.plugin.resolve(strict=True),
                args.legacy, args.restricted, args.deferred, args.exact, args.automatic or bool(args.pending_codemode), args.project_trust,
                args.pending_codemode.resolve(strict=True) if args.pending_codemode else None, args.loadout)
