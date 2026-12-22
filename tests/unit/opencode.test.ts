import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { once } from 'node:events';
import test from 'node:test';
import { OpenCodeProvider } from '../../services/runtime/opencode.ts';

async function fixture(mode: 'success'|'missing-deny'|'unexpected-tool'|'cancel') {
  const calls: {method?:string;url?:string;body:any;auth?:string}[] = [];
  const server = createServer(async (request, response) => {
    let raw = '';
    for await (const data of request) raw += data;
    const body = raw ? JSON.parse(raw) : undefined;
    calls.push({method:request.method,url:request.url,body,auth:request.headers.authorization});
    response.setHeader('Content-Type','application/json');
    if (request.url === '/session' && request.method === 'POST') {
      response.end(JSON.stringify({id:'test-session',permission:mode === 'missing-deny' ? [] : body.permission}));
    } else if (request.url === '/session/test-session/message') {
      if (mode === 'cancel') return;
      response.end(JSON.stringify({
        info:{tokens:{total:240, input:200, output:40, reasoning:0, cache:{read:0,write:0}}},
        parts: mode === 'unexpected-tool' ? [{type:'tool',tool:'bash'}] : [{type:'text',
          text:JSON.stringify({answer:'',tool:'write_file',argumentsJson:'{"name":"resultado.md","content":"listo"}'})}]
      }));
    } else response.end('true');
  });
  server.listen(0,'127.0.0.1');
  await once(server,'listening');
  const address = server.address();
  assert.ok(address && typeof address !== 'string');
  return {
    model: new OpenCodeProvider('codex-demo',`http://127.0.0.1:${address.port}`,'test-server-password'),
    calls, close: async () => { server.closeAllConnections(); await new Promise<void>(done => server.close(() => done())); }
  };
}

const tools = [{type:'function' as const,function:{name:'write_file', description:'Guardar un texto', parameters:{}}}];

test('OpenCode SDK denies native tools and returns an allowlisted tool proposal', async t=>{
  const f = await fixture('success');
  t.after(f.close);
  const result = await f.model.complete([{role:'user',content:'Crear un archivo'}],tools,300,AbortSignal.timeout(5000));
  assert.equal(result.tokens,240);
  assert.equal(result.message.tool_calls?.[0].function.name,'write_file');
  assert.deepEqual(f.calls[0].body.permission,[{permission:'*',pattern:'*',action:'deny'}]);
  assert.deepEqual(f.calls[1].body.model,{providerID:'openai',modelID:'codex-demo'});
  assert.match(f.calls[1].body.system,/solo un objeto JSON/);
  assert.match(f.calls[0].auth ?? '', /^Basic /);
  assert.equal(f.calls.at(-1)?.method,'DELETE');
});

for (const mode of ['missing-deny','unexpected-tool'] as const) {
  test(`OpenCode refuses ${mode} and deletes the temporary session`,async t=>{
    const f = await fixture(mode);
    t.after(f.close);
    await assert.rejects(f.model.complete([],tools,200,AbortSignal.timeout(5000)), /OpenCode/);
    assert.equal(f.calls.at(-1)?.method,'DELETE');
    if (mode === 'missing-deny') assert.ok(!f.calls.some(call=>call.url?.endsWith('/message')));
  });
}

test('aborting a pending prompt requests remote cancellation before deleting the session', async t=>{
  const f = await fixture('cancel');
  t.after(f.close);
  const controller = new AbortController();
  const result = f.model.complete([],tools,200,controller.signal);
  const timer = setInterval(() => {
    if (f.calls.some(call=>call.url?.endsWith('/message'))) controller.abort();
  }, 5);
  try { await assert.rejects(result, /abort/i); }
  finally { clearInterval(timer); }
  assert.deepEqual(f.calls.slice(-2).map(call=>[call.method,call.url]),[
    ['POST','/session/test-session/abort'], ['DELETE','/session/test-session']
  ]);
});
