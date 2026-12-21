"""End-to-end service and event checks with an isolated, model-free native RPC process."""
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
import uuid


def library(directory, name):
    prefix, suffix = {'darwin': ('lib', '.dylib'), 'win32': ('', '.dll')}.get(sys.platform, ('lib', '.so'))
    return (directory / f'{prefix}rpi_{name}{suffix}').resolve(strict=True)


def exercise(proc, policy, grant):
    replies = queue.Queue()

    def collect():
        for line in proc.stdout:
            replies.put(json.loads(line))
        replies.put(None)

    threading.Thread(target=collect, daemon=True).start()
    assert replies.get(timeout=15)['type'] == 'ready'

    def send(kind, **fields):
        key = str(uuid.uuid4())
        proc.stdin.write(json.dumps(dict(id=key, type=kind, **fields)) + '\n')
        proc.stdin.flush()
        return key

    def receive(keys):
        deadline = time.monotonic() + 15
        results = []
        while keys:
            frame = replies.get(timeout=max(0, deadline - time.monotonic()))
            assert frame and frame['type'] not in ('agent_start', 'agent_settled'), frame
            if frame.get('id') in keys:
                assert frame['success'], frame
                keys.remove(frame['id'])
                results.append(frame.get('data'))
        return results

    def call(kind, **fields):
        return receive({send(kind, **fields)})[0]

    def submit(text='task-1 Verify the package'):
        return send('execute_command', command='workflow-todo', args=text)

    def change(routes):
        if routes is None:
            policy.unlink()
        else:
            policy.write_text(json.dumps(routes), encoding='utf-8')
        call('reload_resources')

    def progress(expected):
        for _ in range(80):
            result = call('execute_command', command='stats', args='todos')
            if result['text'] == expected:
                return
            time.sleep(.025)
        raise AssertionError(result)

    # Event authorization is present throughout. A service needs its own grant.
    assert receive({submit()})[0]['status'] == 'unavailable'
    for routes in [[dict(grant, version=2)], [grant, grant],
                   [dict(grant, to=grant['from'], **{'from': grant['to']})]]:
        change(routes)
        assert receive({submit()})[0]['status'] == 'unavailable'
    change([grant])
    assert receive({submit('bad/id invalid')})[0]['status'] == 'invalid'
    results = receive({submit(), submit()})
    assert sorted(reply['status'] for reply in results) == ['created', 'duplicate'], results
    assert [reply['id'] for reply in results if 'id' in reply] == [0], results
    progress('Todo: 0/1')
    change([grant])
    assert receive({submit('task-1 Changed payload')})[0]['status'] == 'duplicate'
    assert receive({submit('task-2 核对结果')})[0]['id'] == 1
    progress('Todo: 0/2')
    change(None)
    assert receive({submit('task-3 Revoked')})[0]['status'] == 'unavailable'
    state = call('execute_command', command='todos')['text']
    assert '0/2 completed' in state and '#0: Verify the package' in state and '#1: 核对结果' in state, state
    call('stop')
    assert proc.wait(timeout=10) == 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('runtime', type=Path)
    parser.add_argument('libraries', type=Path)
    args = parser.parse_args()
    todo, stats, workflow = [library(args.libraries, name) for name in ('todo', 'run_stats', 'workflow')]
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        home = root / 'agent'
        home.mkdir()
        grant = {'from': str(workflow), 'to': str(todo), 'service': 'todo.create', 'version': 1}
        project = root / '.rpi'
        project.mkdir()
        (project / 'plugin-services.json').write_text(json.dumps([grant]), encoding='utf-8')
        (home / 'plugin-events.json').write_text(json.dumps([
            {'from': str(todo), 'to': str(stats), 'topic': 'todo.changed'}]), encoding='utf-8')
        env = dict(PATH=os.environ['PATH'], HOME=tmp, TMPDIR=tmp, RPI_CODING_AGENT_DIR=str(home))
        if 'SYSTEMROOT' in os.environ:
            env['SYSTEMROOT'] = os.environ['SYSTEMROOT']
        command = [args.runtime.resolve(strict=True), '--mode', 'rpc', '--local-only', '--no-session',
                   '--no-context-files', '--no-prompt-templates', '--no-skills', '--extension', todo,
                   '--extension', stats, '--extension', workflow, '--tools', 'todo,workflow',
                   '--provider', 'anthropic', '--api-key', 'offline-fixture']
        with subprocess.Popen(command, cwd=root, env=env, text=True, encoding='utf-8',
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
            try:
                exercise(proc, home / 'plugin-services.json', grant)
            finally:
                if proc.poll() is None:
                    proc.kill()
    print('PASS service grants, version matching, concurrent duplicates, reload, withdrawal and progress')


if __name__ == '__main__':
    main()
