import { readFile } from 'node:fs/promises';
import { join } from 'node:path';
import type { FastifyInstance } from 'fastify';

export function registerVps(app: FastifyInstance, directory: string) {
  app.get('/api/v1/vps/report', async (_, reply) => {
    reply.header('Cache-Control', 'no-store');
    try {
      const report = JSON.parse(await readFile(join(directory, 'latest.json'), 'utf8'));
      const age = Date.now() - Date.parse(report.startedAt);
      if (!Number.isFinite(age) || !report.hosts || !report.feeds) throw new Error();
      return { ...report, stale: age > 30 * 3600_000 || age < 0 };
    } catch {
      return reply.code(503).send({error: 'Informe de VPS no disponible'});
    }
  });
}
