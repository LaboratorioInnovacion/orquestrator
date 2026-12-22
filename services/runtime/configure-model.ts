import { ChatProvider } from './model.ts';
import { OpenCodeProvider } from './opencode.ts';

export function configuredModel(env: NodeJS.ProcessEnv) {
  const provider = env.MODEL_PROVIDER || 'chat';
  if (provider === 'chat') {
    return env.MODEL_NAME && env.MODEL_BASE_URL
      ? new ChatProvider(env.MODEL_NAME, env.MODEL_BASE_URL, env.MODEL_API_KEY ?? '')
      : undefined;
  }
  if (provider === 'opencode') {
    if (!env.MODEL_NAME) throw new Error('Configurá MODEL_NAME con el ID del modelo OpenAI disponible en OpenCode.');
    return new OpenCodeProvider(env.MODEL_NAME, env.OPENCODE_BASE_URL || 'http://127.0.0.1:4096',
      env.OPENCODE_SERVER_PASSWORD, env.OPENCODE_SERVER_USERNAME, env.OPENCODE_DIRECTORY);
  }
  throw new Error('MODEL_PROVIDER admite chat u opencode.');
}
