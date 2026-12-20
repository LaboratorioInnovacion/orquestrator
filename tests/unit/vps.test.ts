import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp,writeFile,rm} from 'node:fs/promises';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import {buildApp} from '../../services/orchestrator/app.ts';

test('VPS inventory requires owner and indicates missing or stale reports',async t=>{
  const dir=await mkdtemp(join(tmpdir(),'vps-'));
  process.env.VPS_REPORT_DIR=dir;
  const token='x'.repeat(32);
  const app=buildApp({token});
  delete process.env.VPS_REPORT_DIR;
  t.after(async()=>{await app.close();await rm(dir,{recursive:true});});
  const url='/api/v1/vps/report';
  const headers={authorization:'Bearer '+token};
  assert.equal((await app.inject(url)).statusCode,401);
  assert.equal((await app.inject({url,headers})).statusCode,503);
  await writeFile(join(dir,'latest.json'),JSON.stringify({startedAt:'2020-01-01T00:00:00Z',hosts:{},feeds:{}}));
  assert.equal((await app.inject({url,headers})).json().stale,true);
});
