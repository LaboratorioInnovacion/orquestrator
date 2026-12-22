import assert from 'node:assert/strict';
import { Store } from '../packages/database/store.ts';
import { ChatProvider } from '../services/runtime/model.ts';
import { Worker } from '../services/runtime/worker.ts';

const url = process.env.MODEL_BASE_URL;
const name = process.env.MODEL_NAME;
if (!url || !name) throw new Error('Configurá MODEL_BASE_URL y MODEL_NAME para probar el modelo.');
const model = new ChatProvider(name, url, process.env.MODEL_API_KEY ?? '');
const store = new Store(':memory:');
try {
  await store.migrate();
  const objective = 'Usá la herramienta write_file para crear verificacion.md con el texto Orquestrator listo. Después confirmá la entrega en una frase.';
  const {projectId} = await store.request({source:'smoke',externalId:'smoke-local',name:'Prueba del modelo',objective,tokenLimit:16000});
  await store.savePlan(projectId,{objective,revision:1,tasks:[
    {key:'smoke',role:'executor',dependsOn:[],deliverable:'verificacion.md',criteria:['El texto del archivo coincide con el pedido']}
  ]});
  await store.query('UPDATE projects SET paused=false WHERE id=$1',[projectId]);
  const worker = new Worker(store,model);
  const run = await worker.claim();
  assert.ok(run);
  await worker.run(run,AbortSignal.timeout(180000));
  const attempt = (await store.query('SELECT status,error,usage FROM attempts WHERE id=$1',[run.attemptId])).rows[0];
  assert.equal(attempt.status,'reviewing',attempt.error ?? 'No se completó la entrega');
  const file = (await store.query('SELECT content FROM artifacts WHERE attempt_id=$1 AND name=$2',
    [run.attemptId,'verificacion.md'])).rows[0];
  assert.equal(file?.content?.trim(),'Orquestrator listo','El modelo no creó el archivo esperado con write_file.');
  console.log(`Modelo ${model.name} verificado con herramientas y artefacto. Tokens registrados: ${attempt.usage}.`);
} finally { await store.close(); }
