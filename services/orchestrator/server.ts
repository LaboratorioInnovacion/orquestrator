import { buildApp } from './app.ts';
import { Store } from '../../packages/database/store.ts';
import { configuredModel, openCodeOptions } from '../runtime/configure-model.ts';
import { ChatProvider } from '../runtime/model.ts';
import { startEngram } from '../runtime/engram.ts';
import { Worker } from '../runtime/worker.ts';

const port=Number(process.env.PORT??3000);
if(!Number.isInteger(port)||port<1||port>65535) throw new Error('PORT inválido.');
const token=process.env.ORCHESTRATOR_TOKEN??'';
if(token.length<32) throw new Error('Configurar ORCHESTRATOR_TOKEN con al menos 32 caracteres.');
const store = new Store(process.env.SQLITE_PATH || './data/orquestrator.sqlite');
await store.migrate();
const model = configuredModel(process.env);
const codexOptions = process.env.MODEL_PROVIDER === 'opencode' ? openCodeOptions(process.env) : undefined;
const fallbackName = process.env.MODEL_FALLBACK_NAME;
const fallbackUrl = process.env.MODEL_FALLBACK_BASE_URL;
if ((fallbackName || fallbackUrl || process.env.MODEL_FALLBACK_API_KEY) && (!model || !fallbackName || !fallbackUrl)) {
  throw new Error('Configurar el modelo principal y completar MODEL_FALLBACK_NAME y MODEL_FALLBACK_BASE_URL.');
}
const fallback = fallbackName && fallbackUrl
  ? new ChatProvider(fallbackName, fallbackUrl, process.env.MODEL_FALLBACK_API_KEY ?? '')
  : undefined;
const memory = process.env.ENGRAM_BINARY
  ? await startEngram(process.env.ENGRAM_BINARY, process.env.ENGRAM_DATA_DIR || './data/engram')
  : undefined;
const worker = model ? new Worker(store, model, undefined, memory?.client, fallback) : undefined;
const app=buildApp({token,logger:true,store,conversationMemory:!!memory,automaticFallback:!!fallback,runtimeEnabled:!!worker,chatModel:model,codexOptions,chatMemory:memory?.client,webhookSecret:process.env.WEBHOOK_SECRET});
app.addHook('onClose',async()=>{try { await worker?.stop(); } finally { await memory?.close(); await store.close(); }});
for(const signal of ['SIGINT','SIGTERM'] as const) process.once(signal,()=>{void app.close().catch(()=>{process.exitCode=1;});});
try {
  await app.listen({host:process.env.HOST??'127.0.0.1',port});
  worker?.start();
} catch {
  app.log.error('No se pudo iniciar el servicio.'); process.exitCode=1; await app.close();
}
