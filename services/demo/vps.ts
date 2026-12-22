import { createServer } from 'node:net';
import { once } from 'node:events';
import { createHash, randomUUID } from 'node:crypto';
import { writeFile, rename } from 'node:fs/promises';
import { join } from 'node:path';
import { z } from 'zod';

const primary = 'ubuntu-demo';
const secondary = 'ubuntu-vinculado-demo';
const packages = [{package: 'paquete-ejemplo', installed: '1.0-demo', security: '1.1-demo', held: false}];
const fingerprint = createHash('sha256').update(JSON.stringify(packages)).digest('hex');
const command = z.discriminatedUnion('action', [
  z.object({action: z.enum(['preview', 'recent']), host: z.string()}),
  z.object({action: z.literal('history'), host: z.string(), before: z.string().optional()}),
  z.object({action: z.literal('status'), id: z.string()}),
  z.object({action: z.literal('approve'), id: z.string(), fingerprint: z.string()})
]);
type Job = {
  id: string; state: 'ready' | 'applied' | 'empty'; createdAt: number;
  approvedAt: number | null; finishedAt: number | null; expiresAt: number;
  result: {packages: typeof packages; fingerprint: string};
  verification?: {pending: typeof packages; rebootRequired: boolean};
};

export async function startDemoVps(directory: string) {
  const jobs = new Map<string, Job>();
  let applied = false;
  const socketPath = join(directory, 'patches.sock');
  const result = (pending: typeof packages) => ({
    os: 'Ubuntu 24.04 LTS · demo', mode: 'report', pending, rebootRequired: false, advisoryStatus: 'recent'
  });
  async function report() {
    const data = {
      startedAt: new Date().toISOString(),
      hosts: {
        [primary]: {policy: 'manual', result: result(applied ? [] : packages)},
        [secondary]: {policy: 'report', result: result([])}
      },
      feeds: {'https://ubuntu.com/security/': {items: [{
        title: 'Boletín de seguridad de ejemplo', date: new Date().toISOString().slice(0, 10)
      }]}}
    };
    await writeFile(join(directory, 'report.tmp'), JSON.stringify(data));
    await rename(join(directory, 'report.tmp'), join(directory, 'latest.json'));
  }
  async function handle(input: unknown) {
    const parsed = command.safeParse(input);
    if (!parsed.success) return {error: 'Operación de demo inválida.'};
    const request = parsed.data;
    if ('host' in request && ![primary, secondary].includes(request.host)) return {error: 'Servidor fuera de la demo.'};
    const hostJobs = 'host' in request && request.host === primary ? [...jobs.values()].reverse() : [];
    if (request.action === 'recent') return {job: hostJobs[0] ?? null};
    if (request.action === 'history') {
      const index = request.before ? hostJobs.findIndex(job => job.id === request.before) : -1;
      if (request.before && index < 0) return {error: 'Comprobante de demo inexistente.'};
      const page = hostJobs.slice(index + 1, index + 21);
      const summaries = page.map(({id, state, createdAt, approvedAt, finishedAt}) => ({id, state, createdAt, approvedAt, finishedAt}));
      return {history: {jobs: summaries, nextBefore: hostJobs.length > index + 21 ? page.at(-1)?.id : null}};
    }
    if (request.action === 'preview') {
      if (request.host !== primary) return {error: 'El VPS vinculado está configurado para consulta.'};
      if (jobs.size >= 100) return {error: 'Reiniciá la demo para iniciar otra sesión.'};
      const now = Date.now() / 1000;
      const job: Job = {id: randomUUID().replaceAll('-', ''), state: applied ? 'empty' : 'ready',
        createdAt: now, expiresAt: now + 600, approvedAt: null, finishedAt: applied ? now : null,
        result: {packages: applied ? [] : packages, fingerprint}};
      jobs.set(job.id, job);
      return {job};
    }
    if (!('id' in request)) return {error: 'Operación de demo inválida.'};
    const job = jobs.get(request.id);
    if (!job) return {error: 'Comprobante de demo inexistente.'};
    if (request.action === 'status') return {job};
    const now = Date.now() / 1000;
    if (job.state !== 'ready' || job.expiresAt <= now || request.fingerprint !== fingerprint || applied) {
      return {error: 'El plan de prueba cambió o venció. Generá otra simulación.'};
    }
    applied = true;
    try { await report(); }
    catch (error) { applied = false; throw error; }
    job.state = 'applied';
    job.approvedAt = now;
    job.finishedAt = Date.now() / 1000;
    job.verification = {pending: [], rebootRequired: false};
    return {job};
  }
  const server = createServer(socket => {
    socket.setEncoding('utf8');
    socket.setTimeout(6500, () => socket.destroy());
    socket.on('error', () => socket.destroy());
    let buffer = '';
    const read = async (chunk: string) => {
      buffer += chunk;
      if (buffer.length > 4096) { socket.destroy(); return; }
      if (!buffer.endsWith('\n')) return;
      socket.off('data', read);
      try { socket.end(JSON.stringify(await handle(JSON.parse(buffer))) + '\n'); }
      catch { socket.end('{"error":"No se pudo completar la operación de prueba."}\n'); }
    };
    socket.on('data', read);
  });
  await report();
  server.listen(socketPath);
  await once(server, 'listening');
  return {socketPath, close: () => new Promise<void>(resolve => server.close(() => resolve()))};
}
