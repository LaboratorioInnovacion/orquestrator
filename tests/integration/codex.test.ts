import assert from 'node:assert/strict';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { test } from 'node:test';
import { chromium } from 'playwright-core';
import { Store } from '../../packages/database/store.ts';
import { buildApp } from '../../services/orchestrator/app.ts';

const token = 'owner-token-for-codex-test-over-32-characters';

test('web links Codex by device code and uses the selected model in a saved chat',
  {skip: !process.env.CHROMIUM_PATH}, async t => {
    let authorized = false;
    let reloaded = false;
    let approve!: () => void;
    const approval = new Promise<void>(resolve => { approve = resolve; });
    let authorizations = 0;
    let selectedModel;
    const upstream = createServer(async (request, response) => {
      let text = '';
      for await (const chunk of request) text += chunk;
      let data: unknown;
      switch (request.url) {
        case '/provider/auth':
          data = {openai: [
            {type:'oauth',label:'ChatGPT Pro/Plus (browser)'},
            {type:'oauth',label:'ChatGPT Pro/Plus (headless)'}
          ]};
          break;
        case '/provider/openai/oauth/authorize':
          assert.deepEqual(JSON.parse(text), {method:1});
          authorizations++;
          data = {url:'https://auth.openai.com/codex/device',method:'auto',instructions:'Enter code: TEST-1234'};
          break;
        case '/provider/openai/oauth/callback':
          assert.deepEqual(JSON.parse(text), {method:1});
          await approval;
          authorized = true;
          data = true;
          break;
        case '/instance/dispose':
          assert.ok(authorized);
          reloaded = true;
          data = true;
          break;
        case '/provider':
          data = {all:[{id:'openai',models:{
            first:{id:'first',name:'Primero',capabilities:{input:{text:true},output:{text:true}}},
            second:{id:'second',name:'Segundo',capabilities:{input:{text:true},output:{text:true}}}
          }}],default:{},connected:reloaded ? ['openai'] : []};
          break;
        case '/session':
          data = {id:'ses_test',permission:JSON.parse(text).permission};
          break;
        case '/session/ses_test/message':
          selectedModel = JSON.parse(text).model;
          data = {info:{tokens:{total:15}},parts:[{type:'text',text:JSON.stringify({
            answer:'Respuesta de la prueba Codex',tool:'',argumentsJson:''
          })}]};
          break;
        case '/session/ses_test':
          data = true;
          break;
        default:
          response.writeHead(404).end();
          return;
      }
      response.writeHead(200, {'Content-Type':'application/json'}).end(JSON.stringify(data));
    });
    upstream.listen(0,'127.0.0.1');
    await once(upstream,'listening');
    const upstreamAddress = upstream.address();
    assert.ok(upstreamAddress && typeof upstreamAddress === 'object');
    const store = new Store(':memory:');
    await store.migrate();
    const app = buildApp({token,store,codexOptions:[`http://127.0.0.1:${upstreamAddress.port}`]});
    const address = await app.listen({host:'127.0.0.1',port:0});
    t.after(async () => {
      approve();
      await app.close();
      upstream.closeAllConnections();
      upstream.close();
      await store.close();
    });
    assert.equal((await app.inject({method:'POST',url:'/api/v1/chat/codex/device',payload:{}})).statusCode,401);
    const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,headless:true,args:['--no-sandbox']});
    t.after(() => browser.close());
    const page = await browser.newPage();
    await page.goto(address);
    await page.getByLabel('Token del propietario').fill(token);
    await page.getByRole('button',{name:'Conectar',exact:true}).click();
    await page.getByRole('button',{name:'Chat',exact:true}).click();
    await page.getByRole('button',{name:'Vincular Codex',exact:true}).click();
    await page.getByText('TEST-1234',{exact:true}).waitFor();
    assert.equal(await page.getByRole('link',{name:'Abrir OpenAI'}).getAttribute('href'),'https://auth.openai.com/codex/device');
    const headers = {authorization:'Bearer '+token};
    const duplicated = await app.inject({method:'POST',url:'/api/v1/chat/codex/device',headers,payload:{}});
    assert.equal(duplicated.statusCode,202);
    assert.equal(authorizations,1);
    approve();
    await page.getByLabel('Modelo para el chat').selectOption('second');
    await page.getByRole('button',{name:'Usar modelo'}).click();
    await page.getByText('Modelo guardado para el chat.',{exact:true}).waitFor();
    const rejected = await app.inject({method:'POST',url:'/api/v1/chat/codex/model',headers,payload:{modelId:'inventado'}});
    assert.equal(rejected.statusCode,409);
    await page.getByLabel('Nombre del chat').fill('Chat de Codex');
    await page.getByRole('button',{name:'Nuevo chat'}).click();
    await page.getByLabel('Tu mensaje').fill('Hola');
    await page.getByRole('button',{name:'Enviar',exact:true}).click();
    await page.getByText('Respuesta de la prueba Codex',{exact:true}).waitFor();
    assert.deepEqual(selectedModel,{providerID:'openai',modelID:'second'});
    const settings = await store.query('SELECT codex_model FROM chat_settings WHERE id=1');
    assert.equal(settings.rows[0].codex_model,'second');
  });
