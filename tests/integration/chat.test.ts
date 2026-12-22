import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { chromium } from 'playwright-core';
import { Store } from '../../packages/database/store.ts';
import { buildApp } from '../../services/orchestrator/app.ts';
import type { ChatMessage, ModelProvider } from '../../services/runtime/model.ts';

const token = 'owner-token-for-chat-test-over-32-characters';
const headers = {authorization: 'Bearer ' + token};
const echo: ModelProvider = {
  name: 'modelo-de-prueba',
  async complete(messages, tools) {
    assert.deepEqual(tools, []);
    return {message: {role:'assistant', content:'Respuesta: ' + messages.at(-1)?.content}, tokens: 72};
  }
};

test('chat persists transcripts, deduplicates requests and keeps session context isolated', async t => {
  const directory = await mkdtemp(join(tmpdir(), 'chat-store-'));
  const path = join(directory, 'test.sqlite');
  let store = new Store(path);
  await store.migrate();
  const seen: ChatMessage[][] = [];
  const provider: ModelProvider = {...echo, async complete(...args) {
    seen.push(args[0]);
    return echo.complete(...args);
  }};
  let app = buildApp({token, store, chatModel: provider});
  t.after(async () => {
    await app.close();
    await store.close();
    await rm(directory, {recursive:true,force:true});
  });
  async function makeSession(title: string) {
    const response = await app.inject({method:'POST',url:'/api/v1/chat/sessions',headers,payload:{title}});
    assert.equal(response.statusCode, 201, response.body);
    return response.json().session.id;
  }
  const one = await makeSession('Primera');
  const two = await makeSession('Segunda');
  const send = (id: string, prompt: string, requestId = randomUUID()) => app.inject({
    method:'POST', url:`/api/v1/chat/sessions/${id}/turns`, headers, payload:{prompt,requestId}
  });
  assert.equal((await app.inject('/api/v1/chat/sessions')).statusCode, 401);
  const key = randomUUID();
  const first = await send(one, 'Mensaje original', key);
  assert.equal(first.statusCode, 200, first.body);
  assert.equal(first.json().turn.answer, 'Respuesta: Mensaje original');
  assert.equal((await send(one, 'Mensaje original', key)).json().turn.position, 1);
  assert.equal((await send(two, 'Mensaje original', key)).statusCode, 409);
  await send(one, 'Continuación');
  assert.match(JSON.stringify(seen[1]), /Mensaje original/);
  await send(two, 'Independiente');
  assert.doesNotMatch(JSON.stringify(seen[2]), /Mensaje original/);

  await app.close();
  await store.close();
  store = new Store(path);
  await store.migrate();
  app = buildApp({token, store});
  const saved = await app.inject({url:`/api/v1/chat/sessions/${one}`,headers});
  assert.equal(saved.json().turns.length, 2);
  assert.equal(saved.headers['cache-control'], 'no-store');
  assert.equal((await send(one, 'Sin proveedor')).statusCode, 503);
});

test('chat rejects a concurrent turn and records provider failure without losing the prompt', async t => {
  const store = new Store(':memory:');
  await store.migrate();
  let markEntered!: () => void;
  let resume!: () => void;
  const entered = new Promise<void>(resolve => { markEntered = resolve; });
  const release = new Promise<void>(resolve => { resume = resolve; });
  const app = buildApp({token, store, chatModel: {...echo, async complete() {
    markEntered();
    await release;
    throw new Error('private provider error');
  }}});
  t.after(async () => { resume(); await app.close(); await store.close(); });
  const created = await app.inject({method:'POST',url:'/api/v1/chat/sessions',headers,payload:{title:'Concurrencia'}});
  const path = `/api/v1/chat/sessions/${created.json().session.id}/turns`;
  const send = (requestId: string) => app.inject({method:'POST',url:path,headers,payload:{prompt:'Mensaje',requestId}});
  const requestId = randomUUID();
  const first = Promise.resolve(send(requestId));
  await entered;
  assert.equal((await send(requestId)).statusCode, 202);
  assert.equal((await send(randomUUID())).statusCode, 409);
  resume();
  const failed = (await first).json().turn;
  assert.equal(failed.state, 'failed');
  assert.equal(failed.prompt, 'Mensaje');
  assert.doesNotMatch(failed.error, /private provider error/);
});

test('web chat creates and reopens sessions on mobile', {skip:!process.env.CHROMIUM_PATH}, async t => {
  const store = new Store(':memory:');
  await store.migrate();
  const app = buildApp({token, store, chatModel: echo});
  const address = await app.listen({host:'127.0.0.1',port:0});
  t.after(async () => { await app.close(); await store.close(); });
  const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH, headless:true, args:['--no-sandbox']});
  t.after(() => browser.close());
  const page = await browser.newPage({viewport:{width:390,height:844}});
  await page.goto(address);
  async function login() {
    await page.getByLabel('Token del propietario').fill(token);
    await page.getByRole('button',{name:'Conectar',exact:true}).click();
    await page.getByRole('button',{name:'Chat',exact:true}).click();
  }
  await login();
  await page.getByLabel('Nombre del chat').fill('Codex de prueba');
  await page.getByRole('button',{name:'Nuevo chat'}).click();
  await page.getByLabel('Tu mensaje').fill('<b>Hola</b>');
  await page.getByRole('button',{name:'Enviar',exact:true}).click();
  await page.getByText('Respuesta: <b>Hola</b>',{exact:true}).waitFor();
  assert.equal(await page.locator('#chat-messages b').count(),0);
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth),true);
  await page.reload();
  await login();
  await page.getByText('Respuesta: <b>Hola</b>',{exact:true}).waitFor();
});
