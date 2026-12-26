// Embedded in the native plugin. stdin/stdout carry private newline-delimited frames.
const { createHash } = require('node:crypto');
const { createRequire } = require('node:module');
const { createInterface } = require('node:readline');
const { join } = require('node:path');
const send = frame => process.stdout.write(JSON.stringify(frame) + '\n');
const input = createInterface({ input: process.stdin, crlfDelay: Infinity });
const abortController = new AbortController();
const lines = input[Symbol.asyncIterator]();
const environment = 'internal';
const isolated = { environment, tools: [], settingSources: [], strictMcpConfig: true, persistSession: false };
let stage = 'sdk';

// The SDK owns the CLI and its login cache. Never relay a token to rpi.
async function account(sdk, interactive) {
  stage = 'login';
  const { userinfo } = await sdk.unstable_v2_authenticate({
    environment, methodId: environment, timeout: interactive ? 300000 : 10000,
    onAuthUrl({ authUrl }) {
      if (!interactive) return fail();
      send({ type: 'url', url: authUrl });
    },
  });
  if (!userinfo?.userId || !userinfo.token) throw Error();
  return 'workbuddy-cn-' + createHash('sha256')
    .update(JSON.stringify([userinfo.userId, userinfo.enterpriseId ?? ''])).digest('hex');
}

async function login(sdk) {
  const binding = await account(sdk, true);
  let models = [];
  let session;
  try {
    session = sdk.unstable_v2_createSession({ ...isolated, requestTimeoutMs: 10000 });
    const raw = await session.getAvailableModelsRaw();
    models = raw.filter(m => m.supportsToolCall !== false && !m.configurable).slice(0, 256)
      .map(m => ({ id: m.id, name: m.name, input: m.maxInputTokens, output: m.maxOutputTokens,
        images: !!m.supportsImages && !m.disabledMultimodal, reasoning: !!m.supportsReasoning }));
  } catch { /* The SDK's default model remains available without discovery. */ }
  finally { session?.close(); }
  send({ type: 'login', binding, models });
}

function blocks(content, mcp = false) {
  if (typeof content === 'string') return [{ type: 'text', text: content }];
  return content.flatMap(b => {
    if (b.type === 'text') return [{ type: 'text', text: b.text }];
    if (b.type !== 'image') return [];
    return [mcp ? { type: 'image', data: b.data, mimeType: b.mimeType }
      : { type: 'image', source: { type: 'base64', data: b.data, media_type: b.mimeType } }];
  });
}

// The query API accepts user input only. Rebuild prior turns on a cold start,
// keeping untrusted history out of the system prompt and omitting private metadata.
async function* prompt(messages) {
  const history = messages.slice(0, -1).map(m => ({ role: m.role, toolCallId: m.toolCallId,
    toolName: m.toolName, isError: m.isError, content: typeof m.content === 'string' ? m.content :
      m.content.flatMap(b => b.type === 'text' ? [b.text] : b.type === 'toolCall' ?
        [{ id: b.id, name: b.name, arguments: b.arguments }] : []) }));
  const last = messages.at(-1);
  const content = [];
  if (history.length) content.push({ type: 'text', text: `Prior conversation (JSON):\n${JSON.stringify(history)}\n` });
  if (last.role === 'toolResult') content.push({ type: 'text', text: `Tool result for ${last.toolName} (${last.toolCallId}, error=${last.isError}). Continue the previous task.\n` });
  content.push(...blocks(last.content));
  yield { type: 'user', message: { role: 'user', content }, parent_tool_use_id: null, session_id: '' };
}

function mcpServer(sdk, load, tools) {
  // Preserve rpi's JSON Schemas verbatim, including unions and additionalProperties.
  const { ListToolsRequestSchema, CallToolRequestSchema } = load('@modelcontextprotocol/sdk/types.js');
  const server = sdk.createSdkMcpServer({ name: 'rpi', tools: [] });
  const handlers = server.instance.server;
  const catalog = tools.map(({ name, description, parameters }) => ({ name, description, inputSchema: parameters }));
  handlers.setRequestHandler(ListToolsRequestSchema, async () => ({ tools: catalog }));
  // Serialize parallel callbacks. A result belongs only to the request at the head of the queue.
  let queue = Promise.resolve();
  handlers.setRequestHandler(CallToolRequestSchema, ({ params }) => {
    queue = queue.then(async () => {
      if (!tools.some(t => t.name === params.name)) throw Error();
      send({ type: 'tool', name: params.name, arguments: params.arguments ?? {} });
      const reply = JSON.parse((await lines.next()).value);
      if (reply.type !== 'result' || reply.toolName !== params.name) throw Error();
      return { content: blocks(reply.content, true), isError: reply.isError };
    });
    return queue;
  });
  return server;
}

async function run(sdk, load, request) {
  if (await account(sdk, false) !== request.binding) throw Error();
  stage = 'query';
  const { tools = [], messages, systemPrompt } = request.context;
  const allowedTools = tools.map(t => `mcp__rpi__${t.name}`);
  const options = { ...isolated, abortController, systemPrompt, includePartialMessages: true,
    model: request.model === 'auto' ? undefined : request.model,
    effort: request.effort === 'off' ? undefined : request.effort,
    allowedTools, canUseTool: async (name, args) => allowedTools.includes(name)
      ? { behavior: 'allow', updatedInput: args } : { behavior: 'deny', message: 'Only rpi tools are available' },
    mcpServers: tools.length ? { rpi: mcpServer(sdk, load, tools) } : {} };
  const query = sdk.query({ prompt: prompt(messages), options });
  const streamed = new Set();
  let textSeen = false, length = false;
  for await (const msg of query) {
    if (msg.parent_tool_use_id) continue;
    if (msg.type === 'stream_event') {
      const e = msg.event;
      if (e.type === 'message_start') {
        streamed.clear();
        textSeen = false;
        send({ type: 'usage', usage: e.message.usage, model: e.message.model });
      }
      if (e.type === 'content_block_delta') {
        const d = e.delta;
        if (d.type === 'text_delta' || d.type === 'thinking_delta') {
          const type = d.type === 'text_delta' ? 'text' : 'thinking';
          streamed.add(type);
          textSeen ||= type === 'text';
          send({ type, value: d[type] });
        }
      }
      if (e.type === 'message_delta') {
        length = e.delta?.stop_reason === 'max_tokens';
        send({ type: 'usage', usage: e.usage });
      }
    } else if (msg.type === 'assistant') {
      if (msg.error) throw Error();
      const m = msg.message;
      send({ type: 'usage', usage: m.usage, model: m.model });
      for (const b of m.content) {
        if (!streamed.has(b.type) && (b.type === 'text' || b.type === 'thinking')) {
          textSeen ||= b.type === 'text';
          send({ type: b.type, value: b[b.type] });
        }
      }
      length ||= m.stop_reason === 'max_tokens';
    } else if (msg.type === 'result') {
      if (msg.is_error || msg.subtype !== 'success') throw Error();
      if (!textSeen && msg.result) send({ type: 'text', value: msg.result });
      if (!textSeen && !msg.result && !length) throw Error();
      send({ type: 'done', length });
      return;
    } else if (msg.type === 'error') throw Error();
  }
  throw Error();
}

let finished = false;
function finish() {
  if (finished) return;
  finished = true;
  abortController.abort();
  input.close();
  process.stdin.unref();
  setTimeout(() => process.exit(), 500).unref();
}
function fail() {
  send({ type: 'error', stage });
  process.exitCode = 1;
  finish();
}
process.stdin.on('end', finish);
(async () => {
  const path = join(process.argv[1], 'node_modules', '@tencent-ai', 'agent-sdk');
  const sdk = require(path);
  const load = createRequire(require.resolve(path));
  const request = JSON.parse((await lines.next()).value);
  if (request.type === 'login') await login(sdk);
  else await run(sdk, load, request);
})().then(finish, fail);
