import { ChatProvider } from './model.ts';
import { OpenCodeProvider } from './opencode.ts';

export function openCodeOptions(env: NodeJS.ProcessEnv) {
  return [env.OPENCODE_BASE_URL || 'http://127.0.0.1:4096', env.OPENCODE_SERVER_PASSWORD,
    env.OPENCODE_SERVER_USERNAME, env.OPENCODE_DIRECTORY] as const;
}

export function configuredModel(env: NodeJS.ProcessEnv) {
  const provider = env.MODEL_PROVIDER || 'chat';
  if (provider === 'chat') {
    return env.MODEL_NAME && env.MODEL_BASE_URL
      ? new ChatProvider(env.MODEL_NAME, env.MODEL_BASE_URL, env.MODEL_API_KEY ?? '')
      : undefined;
  }
  if (provider === 'opencode') {
    return env.MODEL_NAME ? new OpenCodeProvider(env.MODEL_NAME, ...openCodeOptions(env)) : undefined;
  }
  throw new Error('MODEL_PROVIDER admite chat u opencode.');
}
