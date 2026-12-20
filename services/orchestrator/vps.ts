import { execFile } from 'node:child_process';
import { readFile } from 'node:fs/promises';
import { join } from 'node:path';
import { promisify } from 'node:util';
import type { FastifyInstance } from 'fastify';

const execute = promisify(execFile);

export function registerVps(app: FastifyInstance, directory: string) {
  async function latestReport() {
    const report = JSON.parse(await readFile(join(directory, 'latest.json'), 'utf8'));
    const age = Date.now() - Date.parse(report.startedAt);
    if (!Number.isFinite(age) || !report.hosts || !report.feeds) throw new Error('Invalid report');

    const stale = age > 30 * 3600_000 || age < 0;
    let hosts = 0;
    let packages = 0;
    let failures = 0;
    for (const entry of Object.values(report.hosts) as {result?: {pending?: unknown[]}}[]) {
      if (!Array.isArray(entry.result?.pending)) {
        failures++;
        continue;
      }
      if (entry.result.pending.length > 0) {
        hosts++;
        packages += entry.result.pending.length;
      }
    }

    let message = 'La última revisión no encontró parches de seguridad pendientes.';
    if (packages) {
      const pending = packages === 1 ? '1 paquete con un parche pendiente' : `${packages} paquetes con parches pendientes`;
      const servers = hosts === 1 ? '1 servidor' : `${hosts} servidores`;
      message = `Encontré ${pending} en ${servers}. ¿Podés revisar y aplicar los parches de seguridad?`;
    }
    if (failures) {
      const skipped = failures === 1 ? '1 servidor' : `${failures} servidores`;
      message = packages ? `${message} Quedaron equipos sin verificar, en total ${failures}.`
        : `No pude verificar ${skipped}. Revisá el informe para confirmar el estado de los parches.`;
    }
    if (stale) message = `El informe está desactualizado. ${message}`;
    return { ...report, stale, notice: { message, needsAttention: !!(packages || failures || stale) } };
  }

  app.get('/api/v1/vps/report', async (_, reply) => {
    reply.header('Cache-Control', 'no-store');
    try {
      return await latestReport();
    } catch {
      return reply.code(503).send({error: 'Informe de VPS no disponible'});
    }
  });

  app.get('/api/v1/vps/report/audio', async (_, reply) => {
    reply.header('Cache-Control', 'no-store');
    let report;
    try {
      report = await latestReport();
    } catch {
      return reply.code(503).send({error: 'Informe de VPS no disponible'});
    }
    try {
      const { stdout } = await execute('/usr/bin/espeak-ng',
        ['--stdout', '-v', 'es-419', report.notice.message],
        { encoding: 'buffer', timeout: 5000, maxBuffer: 2_000_000 });
      return reply.type('audio/wav').send(stdout);
    } catch {
      return reply.code(503).send({error: 'Voz local no disponible'});
    }
  });
}
