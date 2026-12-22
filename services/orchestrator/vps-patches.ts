import { createConnection } from 'node:net';
import type { FastifyInstance } from 'fastify';
import { z } from 'zod';

const id = z.string().regex(/^[a-f0-9]{32}$/);
const host = z.string().regex(/^[a-zA-Z0-9][a-zA-Z0-9_-]{0,62}$/);
const fingerprint = z.string().regex(/^[a-f0-9]{64}$/);
const history = z.object({
  jobs: z.array(z.object({
    id, state: z.string(), createdAt: z.number(),
    approvedAt: z.number().nullable(), finishedAt: z.number().nullable()
  })).max(20),
  nextBefore: id.nullable()
});
const brokerReply = z.union([z.object({job: z.unknown()}), z.object({history}), z.object({error: z.string()})]);

function askBroker(path: string, request: object): Promise<z.infer<typeof brokerReply>> {
  return new Promise((resolve, reject) => {
    const socket = createConnection(path);
    const timeout = setTimeout(() => socket.destroy(new Error('Agent timed out')), 6000);
    socket.once('connect', () => socket.write(JSON.stringify(request) + '\n'));
    socket.once('error', reject);
    socket.once('close', () => {
      clearTimeout(timeout);
      reject(new Error('Agent disconnected'));
    });
    socket.setEncoding('utf8');
    let response = '';
    socket.on('data', chunk => {
      response += chunk;
      if (response.length > 1_000_000) {
        socket.destroy(new Error('Agent response too large'));
      } else if (response.endsWith('\n')) {
        try { resolve(brokerReply.parse(JSON.parse(response))); }
        catch (error) { reject(error); }
        socket.destroy();
      }
    });
  });
}

export function registerVpsPatches(app: FastifyInstance, path: string) {
  async function request(command: object, reply: import('fastify').FastifyReply) {
    reply.header('Cache-Control', 'no-store');
    try {
      const result = await askBroker(path, command);
      if ('error' in result) return reply.code(409).send(result);
      return result;
    } catch {
      return reply.code(503).send({error: 'No se pudo contactar al agente de parches. Consultá el estado antes de repetir la operación.'});
    }
  }

  app.get('/api/v1/vps/patches/:id', (req, reply) => {
    const params = z.object({id}).safeParse(req.params);
    if (!params.success) return reply.code(400).send({error: 'Operación inválida'});
    return request({action: 'status', id: params.data.id}, reply);
  });
  app.get('/api/v1/vps/patches/recent/:host', (req, reply) => {
    const params = z.object({host}).safeParse(req.params);
    if (!params.success) return reply.code(400).send({error: 'Servidor inválido'});
    return request({action: 'recent', host: params.data.host}, reply);
  });
  app.get('/api/v1/vps/patches/history/:host', (req, reply) => {
    const params = z.object({host}).safeParse(req.params);
    const query = z.object({before: id.optional()}).strict().safeParse(req.query);
    if (!params.success || !query.success) return reply.code(400).send({error: 'Servidor o página inválidos'});
    return request({action: 'history', host: params.data.host, before: query.data.before}, reply);
  });
  app.post('/api/v1/vps/patches', (req, reply) => {
    const body = z.object({host}).strict().safeParse(req.body);
    if (!body.success) return reply.code(400).send({error: 'Servidor inválido'});
    return request({action: 'preview', host: body.data.host}, reply);
  });
  app.post('/api/v1/vps/patches/:id/approve', (req, reply) => {
    const params = z.object({id}).safeParse(req.params);
    const body = z.object({fingerprint}).strict().safeParse(req.body);
    if (!params.success || !body.success) return reply.code(400).send({error: 'Aprobación inválida'});
    return request({action: 'approve', id: params.data.id, fingerprint: body.data.fingerprint}, reply);
  });
}
