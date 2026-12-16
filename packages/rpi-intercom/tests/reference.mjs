// Run the shared scenarios against a pinned, separately built upstream checkout.
// The original runtime owns routing, configuration, reports and handoff. No Pi
// session, Git worktree or real Herdr pane is launched by this adapter.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { setTimeout as wait } from 'node:timers/promises';

const cases = JSON.parse(await readFile(new URL('matrix.json', import.meta.url)));
const checkout = resolve(process.argv[2]);
assert.equal(execFileSync('git', ['rev-parse', 'HEAD'], { cwd: checkout, encoding: 'utf8' }).trim(), cases.reference);
execFileSync('git', ['diff', '--exit-code', 'HEAD', '--', 'src', 'tests'], { cwd: checkout });
// Keep the comparison inventory complete even when changing the pinned source.
const source = await readFile(join(checkout, 'src/index.ts'), 'utf8');
const tools = [...source.matchAll(/^  \['(\w+)',/gm)].map(match => match[1]);
assert.ok(source.includes("name: 'intercom_activate'"));
tools.push('activate');
const mapping = await readFile(new URL('PARITY.md', import.meta.url), 'utf8');
const rows = [...mapping.matchAll(/^\| `(\w+)` \|/gm)].map(match => match[1]);
assert.equal(tools.length, 21);
assert.deepEqual(rows.sort(), tools.sort());
const load = file => import(pathToFileURL(join(checkout, file)));
const { Intercom } = await load('dist/runtime.js');
const { ConfigStore } = await load('dist/config.js');
const { readWorkerReports } = await load('dist/reports.js');
const { fakeWorkspace } = await load('tests/workspace-fixture.mjs');
const root = await mkdtemp(join(tmpdir(), 'intercom-reference-'));
const instances = [], launches = [], seen = {};
let closes = 0;
const options = {
  ...fakeWorkspace,
  observe: () => ({ record() {}, close() {} }),
  launch: async spec => { launches.push(spec.sessionId); return { launched: true }; },
  probe: async agent => ({ sessionId: agent.sessionId, state: 'disconnected', checkedAt: new Date().toISOString(), reason: 'refused' }),
  closeProvider: {
    getIdentity: async () => ({ workspaceId: 'fixture', paneId: 'pane', terminalId: 'term', sessionId: 'a',
      sessionFile: join(root, 'fixture.jsonl'), pid: 123, processStart: '456' }),
    inspect: async (_, id, guard) => { guard(); assert.equal(id, 'a'); },
    close: async (_, id, guard, commit) => {
      guard(); assert.equal(id, 'a'); await commit(); guard(); closes++;
      return { paneClosed: true, workerExited: true };
    },
  },
};
async function start(id) {
  const session = { id, messages: [], busy: false };
  session.runtime = new Intercom({ cwd: root, sessionId: () => id, busy: () => session.busy,
    deliver: (text, busy) => session.messages.push({ text, busy }), setName: async () => {}, notify() {} }, options);
  instances.push(session.runtime);
  await session.runtime.start();
  return session;
}
async function until(predicate) {
  const end = Date.now() + 5000;
  while (!(await predicate())) {
    assert.ok(Date.now() < end, 'upstream operation timed out');
    await wait(10);
  }
}
try {
  await new ConfigStore(root).initialize('c', 12345);
  const c = await start('c'), a = await start('a'), b = await start('b');
  const send = (sender, to, message) => sender.runtime.tool('send', { to, message, subject: cases.subject });
  const configure = (worker, name, description) => c.runtime.tool('configure_worker', {
    sessionId: worker.id, port: worker.runtime.endpoint.port, name, description, projectDirectory: '.',
    worktree: `.work-${worker.id}`, branch: `work/${worker.id}`,
  });
  const reload = to => c.runtime.tool('reload_worker', { to });
  await assert.rejects(send(a, 'Coordinator', cases.question), /anonymous/);
  seen.unconfiguredPeerRejected = true;
  await configure(a, 'Author', 'Write parser'); await reload('Author');
  await configure(b, 'Reviewer', 'Review parser'); await reload('Reviewer');
  b.busy = true;
  await send(a, 'Reviewer', cases.question);
  seen.busyRecipientGotQuestion = b.messages.at(-1).busy && b.messages.at(-1).text.includes(cases.question);
  b.busy = false;
  await send(b, 'Author', cases.answer);
  seen.answerReturned = a.messages.at(-1).text.includes(cases.answer);
  await send(a, 'Coordinator', cases.question);
  seen.coordinatorGotQuestion = c.messages.at(-1).text.includes(cases.question);
  seen.reportedStatuses = [];
  seen.subjectInNotification = false;
  for (const status of cases.statuses) {
    await a.runtime.tool('report_work', { status, subject: cases.subject, summary: cases.summary });
    const [report] = await readWorkerReports(root, ['a']);
    seen.reportedStatuses.push(report.status);
    seen.subjectInNotification ||= c.messages.at(-1).text.includes(cases.subject);
    assert.ok(c.messages.at(-1).text.includes(cases.summary));
  }
  const before = c.messages.length;
  await a.runtime.tool('report_work', { status: 'clear' });
  assert.equal((await readWorkerReports(root, ['a']))[0].status, 'clear');
  seen.clearNotified = c.messages.length !== before;
  const previous = a.messages.length;
  await configure(a, 'Author', cases.responsibility);
  seen.stagedBeforeReload = a.runtime.responsibility.description !== cases.responsibility;
  a.busy = true;
  await assert.rejects(reload('Author'));
  seen.busyReloadRejected = a.runtime.responsibility?.description !== cases.responsibility;
  a.busy = false;
  await reload('Author');
  seen.passiveReload = a.runtime.responsibility.description === cases.responsibility && a.messages.length === previous;
  const request = async () => (await c.runtime.tool('close_worker', { to: 'Author' })).job;
  const job = await request();
  assert.equal((await request()).jobId, job.jobId);
  await until(() => a.messages.at(-1).text.includes('intercom_report_handoff'));
  a.runtime.workerStarted();
  await a.runtime.tool('report_handoff', { jobId: job.jobId, summary: cases.handoff }, 'tool-id');
  const record = async () => (await c.runtime.store.read()).agents.find(entry => entry.sessionId === 'a');
  assert.equal((await record()).closeJob.state, 'awaiting_settlement');
  seen.prematureClose = closes !== 0;
  a.runtime.workerSettled(new Set(['tool-id']));
  await until(async () => (await record()).closeJob.state === 'closed');
  assert.equal(closes, 1);
  seen.duplicateClosedTwice = closes > 1;
  await a.runtime.close();
  await c.runtime.tool('resume_worker', { to: 'Author', confirmClosed: true });
  const restored = await start(launches.at(-1));
  seen.sameWorkerResumed = restored.id === a.id && restored.runtime.responsibility.description === cases.responsibility;
  seen.handoffRetained = (await record()).handoff.summary === cases.handoff;
  assert.deepEqual(seen, cases.observations);
  console.log('PASS reference shared behavior matrix', JSON.stringify(seen));
} finally {
  for (const instance of instances.reverse()) await instance.close();
  await rm(root, { recursive: true, force: true });
}
