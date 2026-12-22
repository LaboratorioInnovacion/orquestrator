import test from 'node:test';
import assert from 'node:assert/strict';
import {createServer} from 'node:net';
import {once} from 'node:events';
import {mkdtemp, rm} from 'node:fs/promises';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {buildApp} from '../../services/orchestrator/app.ts';

test('VPS patch routes authenticate and relay only typed approval data', async t => {
  const directory = await mkdtemp(join(tmpdir(), 'vps-patch-'));
  const path = join(directory, 'control.sock');
  const seen: unknown[] = [];
  const server = createServer(socket => {
    socket.setEncoding('utf8');
    let line = '';
    socket.on('data', text => {
      line += text;
      if (line.endsWith('\n')) {
        seen.push(JSON.parse(line));
        socket.end('{"job":{"state":"applying"}}\n');
      }
    });
  });
  server.listen(path);
  await once(server, 'listening');
  process.env.VPS_PATCH_SOCKET = path;
  const token = 'x'.repeat(32);
  const app = buildApp({token});
  delete process.env.VPS_PATCH_SOCKET;
  t.after(async () => {
    await app.close();
    await new Promise<void>(resolve => server.close(() => resolve()));
    await rm(directory, {recursive: true});
  });
  const job = 'a'.repeat(32);
  const url = `/api/v1/vps/patches/${job}/approve`;
  const fingerprint = 'b'.repeat(64);
  const headers = {authorization: 'Bearer ' + token};
  assert.equal((await app.inject({method:'POST', url, payload:{fingerprint}})).statusCode, 401);
  assert.equal((await app.inject({method:'POST', url, headers, payload:{fingerprint, command:'invalid'}})).statusCode, 400);
  assert.equal((await app.inject({method:'POST', url, headers, payload:{fingerprint}})).json().job.state, 'applying');
  assert.deepEqual(seen, [{action:'approve', id:job, fingerprint}]);
});
