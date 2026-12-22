import { randomBytes } from 'node:crypto';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { Store } from '../../packages/database/store.ts';
import { buildApp } from '../orchestrator/app.ts';
import { startEngram } from '../runtime/engram.ts';
import { Worker } from '../runtime/worker.ts';
import { demoModel, demoObjective, scheduledPlan } from './model.ts';
import { startDemoVps } from './vps.ts';

const host = process.env.HOST ?? '127.0.0.1';
const port = Number(process.env.PORT ?? 3000);
if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error('PORT inválido.');

const token = randomBytes(24).toString('hex');
const webhookSecret = randomBytes(24).toString('hex');
const directory = await mkdtemp(join(tmpdir(), 'orquestrator-demo-'));
const store = new Store(':memory:');
let memory: Awaited<ReturnType<typeof startEngram>> | undefined;
let vps: Awaited<ReturnType<typeof startDemoVps>> | undefined;
let worker: Worker | undefined;
let app: ReturnType<typeof buildApp> | undefined;
let closing: Promise<void> | undefined;
function close() {
  return closing ??= (async () => {
    await Promise.allSettled([app?.close(), worker?.stop()]);
    await Promise.allSettled([vps?.close(), memory?.close(), store.close()]);
    await rm(directory, {recursive: true, force: true});
  })();
}

try {
  await store.migrate();
  await store.request({source: 'demo', externalId: 'main', name: 'Mantenimiento de ejemplo',
    objective: demoObjective, tokenLimit: 150_000, planAutomatically: true});
  const {projectId} = await store.request({source: 'demo', externalId: 'periodic', name: 'Revisión programada',
    objective: scheduledPlan.objective, tokenLimit: 100_000, planAutomatically: false});

  if (process.env.ENGRAM_BINARY) {
    memory = await startEngram(process.env.ENGRAM_BINARY, join(directory, 'engram'));
  }
  vps = await startDemoVps(directory);
  worker = new Worker(store, demoModel, undefined, memory?.client);
  app = buildApp({token, store, runtimeEnabled: true, conversationMemory: !!memory, demo: true,
    chatModel: demoModel, chatMemory: memory?.client, webhookSecret, vpsReportDir: directory, vpsPatchSocket: vps.socketPath});
  const automation = await app.inject({method: 'POST', url: `/api/v1/projects/${projectId}/automations`,
    headers: {authorization: `Bearer ${token}`},
    payload: {name: 'Resumen de prueba', timezone: 'UTC', intervalSeconds: 60, plan: scheduledPlan}});
  if (automation.statusCode !== 201) throw new Error('No se pudo preparar la automatización de demo.');
  await app.listen({host, port});
  worker.start();
  console.log(`Orquestrator demo disponible en el puerto ${port}`);
  console.log(`Token de demo: ${token}`);
  console.log(`Secreto de webhook de demo: ${webhookSecret}`);
  for (const signal of ['SIGINT', 'SIGTERM'] as const) process.once(signal, () => {
    void close().catch(error => { console.error(error); process.exitCode = 1; });
  });
} catch (error) {
  await close();
  throw error;
}
