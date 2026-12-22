import type { FastifyInstance } from 'fastify';
import { z } from 'zod';
import { Conflict, type Store } from '../../packages/database/store.ts';
import { openCodeClient, openCodeModelId, OpenCodeProvider } from '../runtime/opencode.ts';

const providerID = 'openai';
const deviceUrl = 'https://auth.openai.com/codex/device';
const codePattern = /^Enter code:\s+([A-Z0-9]{3,6}-[A-Z0-9]{3,6})\s*$/i;
const methodLabels = new Set(['ChatGPT Pro/Plus (headless)', 'Codex device code (legacy)', 'Codex device code']);
const wait = 15 * 60_000;
type Link =
  | {state: 'idle' | 'starting' | 'authorized'}
  | {state: 'failed'; message: string}
  | {state: 'waiting'; url: string; code: string; expiresAt: number};

export function registerCodex(app: FastifyInstance, store: Store, options: Readonly<Parameters<typeof openCodeClient>>) {
  const client = openCodeClient(...options);
  const closing = new AbortController();
  let link: Link = {state: 'idle'};
  let callback: Promise<void> | undefined;
  let reload: Promise<void> | undefined;
  let needsReload = false;
  const deadline = (ms: number) => AbortSignal.any([closing.signal, AbortSignal.timeout(ms)]);

  app.addHook('preClose', async () => {
    closing.abort();
    await callback;
  });
  app.addHook('onRequest', async (request, reply) => {
    if (request.url.startsWith('/api/v1/chat/codex')) reply.header('Cache-Control', 'no-store');
  });

  async function reloadProvider() {
    if (!needsReload) return;
    reload ??= (async () => {
      const response = await client.instance.dispose({}, {signal: deadline(10_000)});
      if (response.data !== true) throw new Error('No se pudo actualizar el estado de OpenCode.');
      needsReload = false;
    })().finally(() => { reload = undefined; });
    await reload;
  }

  async function catalog() {
    await reloadProvider();
    const {data} = await client.provider.list({}, {signal: deadline(10_000)});
    if (!data) throw new Error('No se pudo consultar OpenCode.');
    const connected = data.connected.includes(providerID);
    const provider = data.all.find(item => item.id === providerID);
    const models = connected ? Object.values(provider?.models ?? {})
      .filter(model => openCodeModelId.test(model.id) && model.status !== 'deprecated' &&
        model.capabilities?.input.text && model.capabilities?.output.text)
      .map(({id, name}) => ({id, name})).sort((a,b) => a.name.localeCompare(b.name)) : [];
    return {connected, models};
  }

  app.get('/api/v1/chat/codex', async (_request, reply) => {
    try {
      const [status, selection] = await Promise.all([catalog(), store.query('SELECT codex_model FROM chat_settings WHERE id=1')]);
      return {...status, link, selected: selection.rows[0]?.codex_model ?? null};
    } catch {
      return reply.code(503).send({error: 'No se pudo consultar OpenCode. Comprobá que su servidor esté iniciado.'});
    }
  });
  app.get('/api/v1/chat/codex/device', async () => ({link}));
  app.post('/api/v1/chat/codex/device', async (_request, reply) => {
    if (callback || link.state === 'starting') return reply.code(202).send({link});
    link = {state: 'starting'};
    try {
      const {data: methods} = await client.provider.auth({}, {signal: deadline(10_000)});
      const method = methods?.[providerID]?.findIndex(entry => entry.type === 'oauth' && methodLabels.has(entry.label)) ?? -1;
      if (method < 0) {
        link = {state: 'failed', message: 'Esta versión de OpenCode no ofrece el método de dispositivo de Codex.'};
        return reply.code(409).send({error: link.message});
      }
      const {data} = await client.provider.oauth.authorize({providerID, method}, {signal: deadline(20_000)});
      const code = data?.instructions ? codePattern.exec(data.instructions)?.[1] : undefined;
      if (!code || data?.method !== 'auto' || data.url !== deviceUrl) throw new Error('Challenge inválido.');
      link = {state: 'waiting', url: deviceUrl, code, expiresAt: Date.now() + wait};
      callback = (async () => {
        try {
          const response = await client.provider.oauth.callback({providerID, method}, {signal: deadline(wait)});
          if (response.data !== true) throw new Error('Autorización rechazada.');
          // OpenCode caches provider loaders per instance, even after OAuth credentials change.
          needsReload = true;
          link = {state: 'authorized'};
        } catch {
          link = {state: 'failed', message: 'La autorización venció o no se completó. Podés solicitar otro código.'};
        } finally { callback = undefined; }
      })();
      return reply.code(202).send({link});
    } catch {
      link = {state: 'failed', message: 'OpenCode no pudo obtener el código. Revisá el acceso a OpenAI y la opción de autorización por dispositivo de tu cuenta.'};
      return reply.code(503).send({error: link.message});
    }
  });
  app.post('/api/v1/chat/codex/model', async (request, reply) => {
    const {modelId} = z.object({modelId: z.string().regex(openCodeModelId)}).strict().parse(request.body);
    let listing;
    try { listing = await catalog(); }
    catch { return reply.code(503).send({error: 'No se pudo consultar el catálogo de OpenCode.'}); }
    if (!listing.models.some(model => model.id === modelId)) throw new Conflict('Elegí un modelo de la cuenta conectada.');
    await store.query('INSERT INTO chat_settings(id,codex_model) VALUES(1,$1) ON CONFLICT(id) DO UPDATE SET codex_model=excluded.codex_model', [modelId]);
    return {model: new OpenCodeProvider(modelId, ...options).name};
  });
  return async () => {
    const {rows: [setting]} = await store.query('SELECT codex_model FROM chat_settings WHERE id=1');
    return setting ? new OpenCodeProvider(setting.codex_model, ...options) : undefined;
  };
}
