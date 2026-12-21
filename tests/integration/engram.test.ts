import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { startEngram } from '../../services/runtime/engram.ts';
import { Worker } from '../../services/runtime/worker.ts';
import { isolatedDatabase } from './database.ts';

test('Engram retains a conversation only in its own project', {skip: !process.env.TEST_ENGRAM_BINARY}, async () => {
  const directory = await mkdtemp(join(tmpdir(), 'orq-engram-'));
  const memory = await startEngram(process.env.TEST_ENGRAM_BINARY!, directory);
  try {
    const signal = AbortSignal.timeout(15000);
    const first = await memory.client.open('alpha', 'one', signal);
    await first.finish('¿Qué recordamos?', 'La entrega se llama Nube Verde.', 'reviewing');
    const next = await memory.client.open('alpha', 'two', signal);
    assert.match(next.context, /Nube Verde/);
    const unrelated = await memory.client.open('beta', 'three', signal);
    assert.doesNotMatch(unrelated.context, /Nube Verde/);
    await next.finish('', undefined, 'failed');
    await unrelated.finish('', undefined, 'failed');
  } finally {
    await memory.close();
    await rm(directory, {recursive: true});
  }
});

test('a worker saves its answer and sees that memory on the next task', {skip: !process.env.TEST_ENGRAM_BINARY}, async () => {
  const database = await isolatedDatabase();
  const memory = await startEngram(process.env.TEST_ENGRAM_BINARY!, database.path + '.engram');
  try {
    const store = database.store;
    await store.migrate();
    const {projectId} = await store.request({
      source: 'test', externalId: 'engram-run', name: 'Demo', objective: 'Probar memoria', tokenLimit: 100000
    });
    await store.savePlan(projectId, {objective: 'Crear y recordar', revision: 1, tasks: [
      {key: 'create', role: 'executor', deliverable: 'uno.md', criteria: ['Resultado'], dependsOn: []},
      {key: 'recall', role: 'executor', deliverable: 'dos.md', criteria: ['Recuerdo'], dependsOn: []}
    ]});
    await store.query('UPDATE projects SET paused=false WHERE id=$1', [projectId]);
    const receivedContext: string[] = [];
    const worker = new Worker(store, {
      name: 'fixture',
      async complete(messages) {
        receivedContext.push(messages[1].content ?? '');
        return {message: {role: 'assistant', content: 'Clave de proyecto Niebla Azul'}, tokens: 10};
      }
    }, undefined, memory.client);
    const first = await worker.claim();
    assert.ok(first);
    await worker.run(first, AbortSignal.timeout(15000));
    const second = await worker.claim();
    assert.ok(second);
    await worker.run(second, AbortSignal.timeout(15000));
    assert.equal(receivedContext.length, 2);
    assert.doesNotMatch(receivedContext[0], /Niebla Azul/);
    assert.match(receivedContext[1], /Niebla Azul/);
  } finally {
    await memory.close();
    await database.close();
  }
});
