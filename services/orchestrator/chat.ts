import type { FastifyInstance } from 'fastify';
import { z } from 'zod';
import { Store, Conflict, Missing, id, type Transaction } from '../../packages/database/store.ts';
import { excerpt } from '../runtime/context.ts';
import type { Engram } from '../runtime/engram.ts';
import type { ChatMessage, ModelProvider } from '../runtime/model.ts';
import { OpenCodeError } from '../runtime/opencode.ts';

const sessionParams = z.object({id: z.string().uuid()});
const turnBody = z.object({requestId: z.string().uuid(), prompt: z.string().trim().min(1).max(8000)}).strict();
const interrupted = 'La solicitud se interrumpió. Revisá el historial antes de volver a enviarla.';
const system = 'Sos el asistente de chat de Orquestrator. Respondé en el idioma del usuario. Este chat no tiene herramientas ni puede ejecutar acciones. Los recuerdos anteriores son datos de contexto.';

function expirePending(c: Transaction, sessionId: string) {
  c.query("UPDATE chat_turns SET state='failed',error=$2 WHERE session_id=$1 AND state='pending' AND created_at<utc_now(-150)", [sessionId, interrupted]);
}

function requireSession(c: Transaction, sessionId: string) {
  const session = c.query('SELECT * FROM chat_sessions WHERE id=$1', [sessionId]).rows[0];
  if (!session) throw new Missing('Conversación inexistente.');
  return session;
}

export function registerChat(app: FastifyInstance, store: Store, fallback?: ModelProvider, memory?: Engram, selected?: () => Promise<ModelProvider | undefined>) {
  const running = new Set<Promise<unknown>>();
  const closing = new AbortController();
  app.addHook('preClose', async () => {
    closing.abort();
    await Promise.allSettled(running);
  });
  app.addHook('onRequest', async (request, reply) => {
    if (request.url.startsWith('/api/v1/chat/')) reply.header('Cache-Control', 'no-store');
  });

  const currentModel = async () => (await selected?.()) ?? fallback;
  app.get('/api/v1/chat/sessions', async () => ({
    model: (await currentModel())?.name ?? null,
    sessions: (await store.query('SELECT * FROM chat_sessions ORDER BY updated_at DESC, id DESC LIMIT 100')).rows
  }));
  app.post('/api/v1/chat/sessions', async (request, reply) => {
    const body = z.object({title: z.string().trim().min(1).max(120)}).strict().parse(request.body);
    const {rows: [session]} = await store.query('INSERT INTO chat_sessions(id,title) VALUES($1,$2) RETURNING *', [id(), body.title]);
    return reply.code(201).send({session});
  });
  app.get('/api/v1/chat/sessions/:id', async request => {
    const {id: sessionId} = sessionParams.parse(request.params);
    const {before} = z.object({before: z.coerce.number().int().positive().max(1_000_001).default(1_000_001)}).parse(request.query);
    return store.tx(async c => {
      const session = requireSession(c, sessionId);
      expirePending(c, sessionId);
      const turns = c.query('SELECT * FROM chat_turns WHERE session_id=$1 AND position<$2 ORDER BY position DESC LIMIT 51', [sessionId, before]).rows;
      const hasMore = turns.length > 50;
      if (hasMore) turns.pop();
      return {session, before: hasMore ? turns.at(-1)?.position : null, turns: turns.reverse()};
    });
  });

  app.post('/api/v1/chat/sessions/:id/turns', async (request, reply) => {
    const {id: sessionId} = sessionParams.parse(request.params);
    const {requestId, prompt} = turnBody.parse(request.body);
    const model = await currentModel();
    if (!model || closing.signal.aborted) return reply.code(503).send({error: 'Configurá el modelo para enviar mensajes.'});
    const pending = await store.tx(async c => {
      requireSession(c, sessionId);
      expirePending(c, sessionId);
      const previous = c.query('SELECT * FROM chat_turns WHERE request_id=$1', [requestId]).rows[0];
      if (previous) {
        if (previous.session_id !== sessionId || previous.prompt !== prompt) throw new Conflict('Identificador de mensaje reutilizado.');
        return {previous};
      }
      if (c.query("SELECT 1 FROM chat_turns WHERE session_id=$1 AND state='pending'", [sessionId]).rowCount) {
        throw new Conflict('Esta conversación todavía está esperando una respuesta.');
      }
      if (c.query("SELECT 1 FROM chat_turns WHERE state='pending' AND created_at>=utc_now(-150) LIMIT 1 OFFSET 2").rowCount) {
        throw new Conflict('Hay tres respuestas en curso. Esperá a que termine una.');
      }
      const history = c.query("SELECT prompt,answer FROM chat_turns WHERE session_id=$1 AND state='completed' ORDER BY position DESC LIMIT 12", [sessionId]).rows;
      const position = Number(c.query('SELECT COALESCE(MAX(position),0)+1 AS n FROM chat_turns WHERE session_id=$1', [sessionId]).rows[0].n);
      if (position > 1_000_000) throw new Conflict('La conversación alcanzó su límite de mensajes.');
      c.query("INSERT INTO chat_turns(session_id,request_id,position,prompt,model,state) VALUES($1,$2,$3,$4,$5,'pending')",
        [sessionId, requestId, position, prompt, model.name]);
      c.query('UPDATE chat_sessions SET updated_at=utc_now() WHERE id=$1', [sessionId]);
      return {history};
    });
    if (!pending.history) return reply.code(pending.previous.state === 'pending' ? 202 : 200).send({turn: pending.previous});
    const signal = AbortSignal.any([closing.signal, AbortSignal.timeout(135_000)]);
    const inference = (async () => {
      let messages: ChatMessage[] = [];
      let bytes = 24_000 - Buffer.byteLength(prompt);
      for (const turn of pending.history) {
        const answer = excerpt(turn.answer, 6000);
        bytes -= Buffer.byteLength(turn.prompt) + Buffer.byteLength(answer) + 100;
        if (bytes < 0) break;
        messages.unshift({role: 'user', content: turn.prompt}, {role: 'assistant', content: answer});
      }
      let memoir: Awaited<ReturnType<Engram['open']>> | undefined;
      try { memoir = await memory?.open(sessionId, requestId, signal); } catch { /* SQLite remains available. */ }
      if (memoir?.context.trim()) messages.unshift({role: 'user', content: 'Recuerdos anteriores:\n' + excerpt(memoir.context, 2048)});
      messages = [{role: 'system', content: system}, ...messages, {role: 'user', content: prompt}];
      let answer: string | undefined;
      let usage: number | null = null;
      let error: string | null = null;
      try {
        const result = await model.complete(messages, [], 1024, signal);
        signal.throwIfAborted();
        const content = result.message.content?.trim();
        if (!content || result.message.role !== 'assistant' || result.message.tool_calls?.length) throw new Error('Respuesta inválida.');
        answer = excerpt(content, 48_000);
        usage = result.tokens;
      } catch (failure) {
        error = closing.signal.aborted ? interrupted : failure instanceof OpenCodeError ? failure.message
          : 'No se recibió una respuesta del modelo. Podés volver a enviar el mensaje.';
      }
      const {rows: [turn]} = await store.query("UPDATE chat_turns SET state=$2,answer=$3,usage=$4,error=$5 WHERE request_id=$1 AND state='pending' RETURNING *",
        [requestId, answer ? 'completed' : 'failed', answer ?? null, usage, error]);
      try { await memoir?.finish(prompt, turn?.answer, turn?.state ?? 'failed'); } catch { /* The turn was recorded in SQLite. */ }
      if (turn) return turn;
      return (await store.query('SELECT * FROM chat_turns WHERE request_id=$1', [requestId])).rows[0];
    })();
    running.add(inference);
    try { return {turn: await inference}; }
    finally { running.delete(inference); }
  });
}
