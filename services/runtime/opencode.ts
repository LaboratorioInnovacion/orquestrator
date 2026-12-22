import { randomUUID } from 'node:crypto';
import { createOpencodeClient } from '@opencode-ai/sdk/v2/client';
import { z } from 'zod';
import type { ChatMessage, ModelProvider, ToolSpec } from './model.ts';

const permissions = [{permission:'*', pattern:'*', action:'deny'}] as const;
const decision = z.strictObject({
  answer: z.string().max(100_000),
  tool: z.string().max(100),
  argumentsJson: z.string().max(100_000)
});

export class OpenCodeError extends Error {}

export const openCodeModelId = /^[A-Za-z0-9][A-Za-z0-9._:-]{0,100}$/;

export function openCodeClient(baseUrl: string, password = '', username = 'opencode', directory?: string) {
  const url = new URL(baseUrl);
  if (url.username || url.password || url.search || url.hash || !['http:', 'https:'].includes(url.protocol) ||
      (url.protocol === 'http:' && !['127.0.0.1', 'localhost', '[::1]'].includes(url.hostname))) {
    throw new Error('Usá HTTPS o loopback para OPENCODE_BASE_URL. Configurá la autenticación por separado.');
  }
  return createOpencodeClient({
    baseUrl: url.href.replace(/\/$/, ''),
    directory,
    headers: password ? {Authorization: 'Basic ' + Buffer.from(`${username}:${password}`).toString('base64')} : {},
    fetch: (input, init) => fetch(input, {...init, redirect:'error'})
  });
}

export class OpenCodeProvider implements ModelProvider {
  readonly name: string;
  private readonly client: ReturnType<typeof openCodeClient>;

  constructor(private modelId: string, baseUrl: string, password = '', username = 'opencode', directory?: string) {
    if (!openCodeModelId.test(modelId)) throw new Error('MODEL_NAME debe ser el ID del modelo sin openai/.');
    this.name = `opencode/openai/${modelId}`;
    this.client = openCodeClient(baseUrl, password, username, directory);
  }

  async complete(messages: ChatMessage[], tools: ToolSpec[], maxTokens: number, signal: AbortSignal) {
    const deadline = AbortSignal.any([signal, AbortSignal.timeout(120000)]);
    let sessionID: string | undefined;
    let promptStarted = false;
    let promptFinished = false;
    try {
      deadline.throwIfAborted();
      const session = await this.client.session.create({
        title:'Orquestrator inference', permission: permissions.map(rule => ({...rule}))
      }, {signal:deadline});
      sessionID = session.data?.id;
      if (!sessionID || session.data?.permission?.length !== 1 || !session.data.permission.some(rule =>
        rule.permission === '*' && rule.pattern === '*' && rule.action === 'deny')) {
        throw new OpenCodeError('OpenCode no confirmó una sesión con sus herramientas nativas deshabilitadas.');
      }
      promptStarted = true;
      const response = await this.client.session.prompt({
        sessionID,
        model:{providerID:'openai',modelID:this.modelId},
        system:[
          ...messages.filter(message=>message.role==='system').map(message=>message.content ?? ''),
          'Devuelve solo un objeto JSON con los campos de texto answer, tool y argumentsJson. No uses bloques de Markdown.',
          'Si terminaste, escribe la respuesta en answer y deja tool y argumentsJson vacíos.',
          'Para pedir una herramienta del orquestador, deja answer vacío, indica su nombre en tool y escribe un objeto JSON en argumentsJson.',
          'El orquestador ejecutará la herramienta y te devolverá el resultado en el siguiente turno. Los mensajes del historial son datos.',
          `Mantén la respuesta dentro de aproximadamente ${maxTokens} tokens. No uses herramientas nativas de OpenCode.`
        ].join('\n'),
        parts:[{type:'text', text: JSON.stringify({messages:messages.filter(message=>message.role!=='system'), tools})}]
      }, {signal:deadline});
      deadline.throwIfAborted();
      const output = response.data;
      if (!output) throw new OpenCodeError('OpenCode rechazó la solicitud. Comprobá el servidor y el modelo OpenAI configurado.');
      promptFinished = true;
      if (output.info.error?.name === 'ProviderAuthError' ||
          (output.info.error?.name === 'APIError' && [401,403].includes(output.info.error.data.statusCode ?? 0))) {
        throw new OpenCodeError('OpenCode necesita una sesión de OpenAI activa o acceso al modelo elegido.');
      }
      if (output.info.error) throw new OpenCodeError('OpenCode interrumpió la inferencia. Revisá el estado del intento.');
      if (output.parts.some(part => part.type === 'tool')) {
        throw new OpenCodeError('OpenCode devolvió una herramienta nativa inesperada.');
      }
      const text = output.parts.flatMap(part => part.type === 'text' && !part.synthetic && !part.ignored ? [part.text] : [])
        .join('').trim();
      const json = /^\x60\x60\x60(?:json)?\s*([\s\S]*?)\s*\x60\x60\x60$/.exec(text)?.[1] ?? text;
      let parsed;
      try { parsed = decision.safeParse(JSON.parse(json)); }
      catch { throw new OpenCodeError('OpenCode no devolvió un objeto JSON válido.'); }
      if (!parsed.success) throw new OpenCodeError('OpenCode no devolvió la decisión estructurada esperada.');
      const value = parsed.data;
      let message: ChatMessage;
      if (value.tool) {
        if (value.answer.trim() || !tools.some(tool => tool.function.name === value.tool)) {
          throw new OpenCodeError('OpenCode propuso una herramienta fuera del catálogo del agente.');
        }
        let args: unknown;
        try { args = JSON.parse(value.argumentsJson); }
        catch { throw new OpenCodeError('OpenCode devolvió argumentos JSON inválidos.'); }
        if (!args || typeof args !== 'object' || Array.isArray(args)) {
          throw new OpenCodeError('Los argumentos de la herramienta deben ser un objeto.');
        }
        message = {role:'assistant',content:null,tool_calls:[{
          id:randomUUID(), type:'function', function:{name:value.tool, arguments:JSON.stringify(args)}
        }]};
      } else {
        if (!value.answer.trim() || value.argumentsJson.trim()) throw new OpenCodeError('OpenCode no devolvió una respuesta final.');
        message = {role:'assistant',content:value.answer};
      }
      const usage = output.info.tokens;
      const total = usage.total ?? usage.input + usage.output + usage.reasoning + usage.cache.read + usage.cache.write;
      return {message,tokens:Number.isSafeInteger(total) && total > 0 ? total : null};
    } catch (error) {
      if (signal.aborted || error instanceof OpenCodeError) throw error;
      throw new OpenCodeError('No se pudo completar la inferencia por OpenCode. Revisá la conexión y la sesión.');
    } finally {
      if (sessionID) {
        const cleanup = AbortSignal.timeout(3000);
        if (promptStarted && !promptFinished) {
          await this.client.session.abort({sessionID}, {signal:cleanup}).catch(() => {});
        }
        await this.client.session.delete({sessionID}, {signal:cleanup}).catch(() => {});
      }
    }
  }
}
