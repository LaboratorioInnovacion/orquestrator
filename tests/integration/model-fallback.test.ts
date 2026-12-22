import assert from 'node:assert/strict';
import {createServer} from 'node:http';
import {once} from 'node:events';
import test from 'node:test';
import {ChatProvider, type ChatMessage, type ModelProvider} from '../../services/runtime/model.ts';
import {Worker} from '../../services/runtime/worker.ts';
import {isolatedDatabase} from './database.ts';

async function activeTask(store: Awaited<ReturnType<typeof isolatedDatabase>>['store']) {
  await store.migrate();
  const {projectId} = await store.request({source:'fixture', externalId:'test',
    name:'Modelos', objective:'Completar el informe', tokenLimit:100000});
  await store.savePlan(projectId,{revision:1, objective:'Crear informe', tasks:[
    {key:'report', role:'executor', dependsOn:[], deliverable:'report.md', criteria:['Citar la fuente']}
  ]});
  await store.query('UPDATE projects SET paused=false WHERE id=$1',[projectId]);
  return projectId;
}

test('explicit 429 switches model in the same attempt without replaying the completed tool', async t => {
  const db = await isolatedDatabase();
  t.after(() => db.close());
  const projectId = await activeTask(db.store);
  let primaryCalls = 0;
  const server = createServer((request, response) => {
    request.resume();
    request.on('end', () => {
      primaryCalls++;
      response.setHeader('Content-Type','application/json');
      if (primaryCalls !== 1) {
        response.statusCode = 429;
        response.end('{}');
        return;
      }
      response.end(JSON.stringify({choices:[{message:{role:'assistant',content:null,tool_calls:[
        {id:'previous-call',type:'function',function:{name:'remember',
          arguments:JSON.stringify({key:'test',content:'resultado',source:'prueba'})}}
      ]}}],usage:{total_tokens:100}}));
    });
  });
  server.listen(0,'127.0.0.1');
  await once(server,'listening');
  t.after(() => new Promise<void>(done => server.close(() => done())));
  const address = server.address();
  assert.ok(address && typeof address !== 'string');
  const messagesReceived: ChatMessage[][] = [];
  const backup: ModelProvider = {name:'backup', async complete(messages) {
    messagesReceived.push(messages);
    return {message:{role:'assistant',content:'El informe cita la fuente.'},tokens:120};
  }};
  const worker = new Worker(db.store,new ChatProvider('primary',`http://127.0.0.1:${address.port}/v1`,''),undefined,undefined,backup);
  const run = await worker.claim();
  assert.ok(run);
  await worker.run(run, AbortSignal.timeout(10000));
  assert.equal(primaryCalls,2);
  assert.equal(messagesReceived.length,1);
  const previous = messagesReceived[0].find(message => message.tool_call_id === 'previous-call');
  assert.match(previous?.content ?? '', /"revision":1/);
  assert.equal((await db.store.query('SELECT count(*) AS n FROM memories WHERE project_id=$1',[projectId])).rows[0].n,1);
  const attempt = (await db.store.query('SELECT model,usage,status FROM attempts WHERE id=$1',[run.attemptId])).rows[0];
  assert.deepEqual(attempt,{model:'backup', usage:220, status:'reviewing'});
  const history = (await db.store.query("SELECT payload FROM events WHERE type='run.model_fallback'")).rows;
  assert.equal(history.length,1);
  assert.equal(history[0].payload.reason,'rate_limit');
});

test('ambiguous inference failure never triggers the backup', async t => {
  const db = await isolatedDatabase();
  t.after(() => db.close());
  await activeTask(db.store);
  let backupCalls = 0;
  const primary: ModelProvider = {name:'primary', async complete() { throw new Error('Socket interrupted'); }};
  const backup: ModelProvider = {name:'backup', async complete() {
    backupCalls++;
    return {message:{role:'assistant',content:'unexpected'},tokens:0};
  }};
  const worker = new Worker(db.store,primary,undefined,undefined,backup);
  const run = await worker.claim();
  assert.ok(run);
  await worker.run(run, AbortSignal.timeout(10000));
  assert.equal(backupCalls,0);
  assert.equal((await db.store.query('SELECT status FROM attempts')).rows[0].status,'needs_reconciliation');
});
