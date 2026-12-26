// Offline CLI double. The actual Tencent SDK handles control requests and MCP transport.
const { createInterface } = require('node:readline');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const cache = __filename + '.login';
fs.appendFileSync(__filename + '.pids', process.pid + '\n');
if (process.argv.includes('--version')) { console.log('2.192.0'); process.exit(); }
const send = frame => console.log(JSON.stringify(frame));
const account = { userId: 'fixture-user', token: 'fixture-private-token' };
const control = (request_id, request) => send({ type: 'control_request', request_id, request });
const mcp = (id, method, params) => control(String(id), { subtype: 'mcp_message', server_name: 'rpi',
  message: { jsonrpc: '2.0', id, method, params } });
const stream = event => send({ type: 'stream_event', event });
createInterface({ input: process.stdin }).on('line', line => {
  const frame = JSON.parse(line);
  if (frame.type === 'control_request') {
    const { request_id, request } = frame;
    const reply = response => send({ type: 'control_response', response: { subtype: 'success', request_id, response } });
    if (request.subtype === 'authenticate') {
      assert.equal(request.environment, 'internal');
      control('login', { subtype: 'auth_url_callback', authState: { authUrl: 'https://www.codebuddy.cn/login' } });
    } else if (request.subtype === 'get_available_models') {
      reply({ rawModels: [{ id: 'fixture-model', maxInputTokens: 65536, supportsToolCall: true, supportsImages: true },
        { id: 'no-tools', supportsToolCall: false }] });
    } else reply(fs.existsSync(cache) ? { account } : {});
  } else if (frame.type === 'control_response') {
    const { request_id, response } = frame.response;
    if (request_id === 'login') {
      fs.writeFileSync(cache, 'logged-in');
      control('finish', { subtype: 'auth_result_callback', success: true, userinfo: account });
    } else if (request_id === '1') {
      mcp(2, 'tools/list', {});
    } else if (request_id === '2') {
      const tools = response.mcp_response.result.tools;
      assert.equal(tools[0].inputSchema.required[0], 'city');
      mcp(3, 'tools/call', { name: 'weather', arguments: { city: 'Hangzhou' } });
    } else if (request_id === '3') {
      assert.equal(response.mcp_response.result.content[0].text, 'sunny');
      stream({ type: 'message_start', message: { model: 'fixture-model', usage: { input_tokens: 15 } } });
      stream({ type: 'content_block_delta', delta: { type: 'text_delta', text: 'Sunny.' } });
      send({ type: 'assistant', message: { content: [{ type: 'text', text: 'Sunny.' }], usage: { output_tokens: 3 } } });
      send({ type: 'result', subtype: 'success', is_error: false, result: 'Sunny.' });
    }
  } else if (frame.type === 'user') {
    const args = process.argv;
    assert(args.includes('--strict-mcp-config'));
    assert(args.includes('--no-session-persistence'));
    assert.equal(args[args.indexOf('--tools') + 1], '');
    assert.equal(args[args.indexOf('--setting-sources') + 1], 'none');
    const content = frame.message.content;
    const text = content.at(-1).text;
    if (text === 'Follow up?') {
      const history = content[0].text;
      assert(history.includes('"role":"toolResult"') && history.includes('"name":"weather"')
        && history.includes('"sunny"'));
      stream({ type: 'message_start', message: { model: 'fixture-model', usage: { input_tokens: 7 } } });
      stream({ type: 'content_block_delta', delta: { type: 'text_delta', text: 'History received.' } });
      send({ type: 'assistant', message: { content: [{ type: 'text', text: 'History received.' }], usage: { output_tokens: 2 } } });
      send({ type: 'result', subtype: 'success', is_error: false, result: 'History received.' });
      return;
    }
    stream({ type: 'content_block_delta', delta: { type: 'thinking_delta', thinking: 'Checking.' } });
    if (text === 'stall') return;
    mcp(1, 'initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'test', version: '1' } });
  }
});
