// NODE_PATH=/path/to/node_modules node rust-mvp/tests/slash-browser.cjs /path/to/orquestrator-rust
// Set CHROMIUM_EXECUTABLE when using a browser outside Playwright's cache.
const assert = require('node:assert/strict');
const { spawn } = require('node:child_process');
const { once } = require('node:events');
const { mkdtemp, readFile, writeFile, rm, appendFile } = require('node:fs/promises');
const { createServer } = require('node:http');
const { tmpdir } = require('node:os');
const { join, resolve } = require('node:path');
const { createInterface } = require('node:readline');

function startProviderFixture() {
  const port = Number(process.argv[process.argv.indexOf('--port') + 1]);
  const model = (id, name) => ({
    id, name, capabilities: { input: { text: true }, output: { text: true } },
  });
  createServer(async (request, response) => {
    const body = [];
    for await (const chunk of request) body.push(chunk);
    const input = body.length ? JSON.parse(Buffer.concat(body)) : undefined;
    const reply = data => {
      response.setHeader('Content-Type', 'application/json');
      response.end(JSON.stringify(data));
    };
    switch (`${request.method} ${request.url}`) {
      case 'GET /global/health': return reply({ healthy: true });
      case 'GET /provider':
        return reply({ connected: ['openai', 'unexposed'], all: [
          { id: 'openai', models: { first: model('first', 'First'), second: model('second', 'Second') } },
          { id: 'unexposed', models: { third: model('third', 'Third') } },
        ] });
      case 'GET /provider/auth':
        return reply({ openai: [{ type: 'oauth', label: 'ChatGPT Pro/Plus (headless)' }] });
      case 'POST /provider/openai/oauth/authorize':
        await appendFile(process.env.SLASH_TEST_CAPTURE, JSON.stringify({ authorized: input }) + '\n');
        return reply({ url: 'https://auth.openai.com/codex/device', method: 'auto', instructions: 'Enter code: TEST-CODE' });
      case 'POST /provider/openai/oauth/callback':
        await new Promise(resolve => setTimeout(resolve, 1800));
        return reply(true);
      case 'POST /instance/dispose': return reply(true);
      case 'POST /session': return reply({ id: 'test-session', permission: input.permission });
      case 'DELETE /session/test-session': return reply(true);
      case 'POST /session/test-session/message':
        await appendFile(process.env.SLASH_TEST_CAPTURE, JSON.stringify(input) + '\n');
        return reply({ parts: [{ type: 'text', text: 'Fixture response' }] });
      default: response.writeHead(404).end();
    }
  }).listen(port, '127.0.0.1');
}

async function withDaemon(mode, run) {
  const temp = await mkdtemp(join(tmpdir(), 'orquestrator-slash-'));
  const fixture = join(temp, 'opencode-fixture');
  const capturePath = join(temp, 'record.jsonl');
  await writeFile(fixture, '#!/bin/sh\nexec node "$SLASH_TEST_SCRIPT" --fixture "$@"\n', { mode: 0o700 });
  await writeFile(capturePath, '');
  const args = mode === 'demo' ? ['--demo'] : ['--opencode-bin', fixture];
  if (mode === 'api') {
    const path = join(temp, 'placeholder');
    await writeFile(path, 'fixture-not-a-credential', { mode: 0o600 });
    args.push('--openai-api-key-file', path);
  }
  const child = spawn(resolve(process.argv[2] ?? 'rust-mvp/target/debug/orquestrator-rust'),
    [...args, '--no-browser', '--port', '0', '--data', join(temp, 'data')],
    { stdio: ['ignore', 'pipe', 'inherit'], env: {
      ...process.env, SLASH_TEST_SCRIPT: __filename, SLASH_TEST_CAPTURE: capturePath,
    } });
  const exited = once(child, 'close');
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  try {
    const base = (await lines.next()).value?.match(/^Panel: (.+)$/)?.[1];
    const token = (await lines.next()).value?.match(/^Token del panel: (.+)$/)?.[1];
    assert.ok(base && token);
    const api = async (path, body) => {
      const response = await fetch(`${base}/api${path}`, {
        method: body === undefined ? 'GET' : 'POST',
        headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json' },
        body: body === undefined ? undefined : JSON.stringify(body),
      });
      assert.ok(response.ok, `${path}: ${response.status}`);
      return response.json();
    };
    const captured = async () => (await readFile(capturePath, 'utf8')).trim().split('\n').filter(Boolean).map(JSON.parse);
    await run({ base, token, api, temp, captured });
  } finally {
    child.kill('SIGINT');
    await exited;
    await rm(temp, { recursive: true, force: true });
  }
}

async function signIn(page, base, token, desktop = false) {
  await page.goto(base + (desktop ? '/desktop' : '/'));
  await page.locator('#token').fill(token);
  await page.locator('#login-form button').click();
  await page.locator('#prompt').waitFor();
  return page.locator('#prompt');
}

async function liveWorkflow(page, mode, { base, token, api, temp, captured }) {
  await api('/model', { model: 'first' });
  const other = await api('/sessions', { title: 'Other chat' });
  const target = await api('/sessions', { title: 'Target chat', directory: temp });
  const posts = [];
  page.on('request', request => {
    if (request.method() === 'POST' && request.url().startsWith(`${base}/api`)) {
      posts.push(new URL(request.url()).pathname);
    }
  });
  const desktop = mode === 'api';
  const prompt = await signIn(page, base, token, desktop);
  await prompt.fill('/co');
  assert.equal(await page.locator('#slash-options button').count(), 1);
  await prompt.press('ArrowDown');
  await page.locator('#slash-options button:focus').getByText('/connect', { exact: false }).waitFor();
  await page.keyboard.press('Enter');
  const provider = mode === 'api' ? 'OpenAI API' : 'Codex (OpenAI)';
  await page.locator('#settings-provider').getByText(provider, { exact: true }).waitFor();
  assert.deepEqual(posts, []);
  if (mode === 'api') {
    await page.locator('#provider-scope').getByText(/No se pueden agregar cuentas/).waitFor();
    assert.ok(await page.locator('#link').isHidden());
    assert.equal(await page.locator('#settings-view input[type=password]').count(), 0);
  } else {
    await page.locator('#link').click();
    await page.locator('#challenge').getByText('TEST-CODE', { exact: true }).waitFor();
    assert.deepEqual(posts, ['/api/codex/device']);
    assert.deepEqual(await captured(), [{ authorized: { method: 0 } }]);
    await page.locator('#challenge').waitFor({ state: 'hidden' });
    assert.equal((await api('/codex/device')).state, 'authorized');
  }
  await page.locator('#settings-chat-model').click();
  const picker = page.locator('#chat-model');
  await picker.waitFor();
  assert.equal(await picker.inputValue(), 'first');
  const options = await picker.locator('option').allTextContents();
  assert.equal(options.length, 3);
  assert.ok(options[2].startsWith(`${provider} · Second`));
  await picker.selectOption('second');
  assert.equal((await api(`/sessions/${target.id}/model`)).selected, null);
  const saved = page.waitForResponse(`${base}/api/sessions/${target.id}/model`);
  await page.locator('#chat-model-save').click();
  assert.deepEqual(await (await saved).json(), { selected: 'second' });
  await page.locator('#chat-model-dialog').waitFor({ state: 'hidden' });
  await page.locator('#composer-model').getByText(/Second/).waitFor();
  assert.equal((await api('/settings')).selected, 'first');
  assert.equal((await api(`/sessions/${other.id}/model`)).selected, null);
  assert.equal(posts.filter(path => path.endsWith('/runs')).length, 0);
  assert.deepEqual(await api(`/sessions/${target.id}/runs`), []);
  await page.locator('#composer-folder').getByText(temp.split('/').at(-1)).waitFor();
  await prompt.fill('First real message');
  await page.locator('#send').click();
  await page.locator('#messages').getByText('Fixture response').waitFor();
  const [body] = (await captured()).filter(item => item.model);
  assert.deepEqual(body.model, { providerID: 'openai', modelID: 'second' });
  assert.deepEqual(JSON.parse(body.parts[0].text), [{ role: 'user', content: 'First real message' }]);
  await page.locator('#sessions button').filter({ hasText: 'Other chat' }).click();
  await page.locator('#composer-model').getByText(/First/).waitFor();
  if (desktop) {
    await page.locator('#desktop-commands').click();
    await page.getByRole('button', { name: /\/models · Modelo/ }).click();
  } else {
    await prompt.fill('/models');
    await prompt.press('Enter');
  }
  await picker.waitFor();
  assert.equal(await picker.inputValue(), 'first');
  await page.keyboard.press('Escape');
  assert.deepEqual(await api(`/sessions/${other.id}/runs`), []);
}

async function demoWorkflow(page, { base, token, api, captured }) {
  const prompt = await signIn(page, base, token);
  await prompt.fill('/');
  assert.equal(await page.locator('#slash-options button').count(), 4);
  await prompt.press('Escape');
  assert.ok(await page.locator('#slash-menu').isHidden());
  await prompt.fill('/not-a-command');
  await page.locator('#slash-empty').waitFor();
  await page.locator('#send').click();
  await page.locator('#notice').getByText(/Comando desconocido/).waitFor();
  await prompt.fill('/models');
  await prompt.press('Enter');
  await page.locator('#chat-model-status').getByText(/modelo simulado/).waitFor();
  assert.ok(await page.locator('#chat-model-form').isHidden());
  await page.keyboard.press('Escape');
  await prompt.fill('/connect');
  await page.locator('#send').click();
  await page.locator('#provider-scope').getByText(/No conecta cuentas/).waitFor();
  assert.ok(await page.locator('#link').isHidden());
  await page.locator('#settings-back').click();
  assert.equal(await page.locator('#prompt:focus').count(), 1);
  await prompt.fill('/sessions');
  await prompt.press('Enter');
  await page.locator('#search-chat:focus').waitFor();
  await prompt.fill('/new');
  await prompt.press('Enter');
  await page.locator('#new-chat-dialog').waitFor();
  await page.locator('#cancel-new-chat').click();
  assert.deepEqual(await api('/sessions'), []);
  assert.deepEqual(await captured(), []);
}

async function main() {
  const { chromium } = require('playwright-core');
  const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_EXECUTABLE });
  try {
    for (const mode of ['demo', 'codex', 'api']) {
      await withDaemon(mode, async fixture => {
        const page = await browser.newPage();
        try {
          if (mode === 'demo') await demoWorkflow(page, fixture);
          else await liveWorkflow(page, mode, fixture);
          console.log(`PASS ${mode}`);
        } finally {
          await page.close();
        }
      });
    }
  } finally {
    await browser.close();
  }
}

if (process.argv[2] === '--fixture') startProviderFixture();
else main().catch(error => { console.error(error); process.exitCode = 1; });
