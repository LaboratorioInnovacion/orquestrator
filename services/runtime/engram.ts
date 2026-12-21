import { spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { mkdir } from 'node:fs/promises';
import { resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { z } from 'zod';

export class Engram {
  constructor(private endpoint: URL, private token: string) {}

  private async request(path: string, signal: AbortSignal, body?: object) {
    const response = await fetch(new URL(path, this.endpoint), {
      method: body ? 'POST' : 'GET',
      headers: {
        Authorization: `Bearer ${this.token}`,
        ...(body ? { 'Content-Type': 'application/json' } : {})
      },
      body: body ? JSON.stringify(body) : undefined,
      redirect: 'error',
      signal: AbortSignal.any([signal, AbortSignal.timeout(3000)])
    });
    if (!response.ok) {
      await response.body?.cancel();
      throw new Error(`Engram HTTP ${response.status}`);
    }
    return response.json();
  }

  async open(projectId: string, attemptId: string, signal: AbortSignal) {
    const project = `orquestrator-${projectId}`;
    const session = `orquestrator-${attemptId}`;
    const health = await this.request('/health', signal);
    if (health.capabilities?.isolated_session_registration !== true) {
      throw new Error('Engram requiere soporte de sesiones aisladas');
    }
    await this.request('/sessions', signal, { id: session, project, ownership_mode: 'project_owned', isolated: true });
    const query = new URLSearchParams({
      project, scope: 'project', observations: '6', prompts: '-1', sessions: '-1', pinned: '2', max_bytes: '2048'
    });
    const result = z.object({ context: z.string() }).parse(await this.request(`/context?${query}`, signal));
    return {
      context: result.context,
      finish: async (question: string, answer: string | undefined, status: string) => {
        const deadline = AbortSignal.timeout(5000);
        try {
          if (answer?.trim()) {
            await this.request('/observations', deadline, {
              session_id: session, project, scope: 'project', type: 'conversation',
              title: 'Conversación del orquestador', capture_prompt: false,
              content: `Pedido: ${question.slice(0, 1500)}\nRespuesta: ${answer.slice(0, 3500)}`,
              operation_id: session
            });
          }
        } finally {
          await this.request(`/sessions/${session}/end`, deadline, { summary: status });
        }
      }
    };
  }
}

export async function startEngram(binary: string, directory: string) {
  const data = resolve(directory);
  await mkdir(data, { recursive: true, mode: 0o700 });
  const token = randomBytes(32).toString('hex');
  const child = spawn(binary, ['serve', '--session-owned'], {
    cwd: data, stdio: ['pipe', 'pipe', 'inherit'],
    env: { PATH: process.env.PATH, HOME: data, ENGRAM_DATA_DIR: data, ENGRAM_TOKEN: token }
  });
  child.stdin.on('error', () => {});
  const stopped = new Promise<void>(resolveExit => child.once('close', () => resolveExit()));
  const lines = createInterface({ input: child.stdout });
  try {
    const endpoint = await new Promise<URL>((resolveEndpoint, reject) => {
      const timeout = setTimeout(() => reject(new Error('Engram no inició a tiempo')), 10000);
      child.once('error', reject);
      child.once('exit', () => reject(new Error('Engram se detuvo durante el arranque')));
      lines.once('close', () => clearTimeout(timeout));
      lines.once('line', line => {
        try {
          const ready = z.object({ protocol: z.literal('engram-session-owned-v1'), endpoint: z.url() }).parse(JSON.parse(line));
          const url = new URL(ready.endpoint);
          if (url.protocol !== 'http:' || url.hostname !== '127.0.0.1' || !url.port || url.username || url.password) {
            throw new Error('Engram no abrió un puerto local');
          }
          resolveEndpoint(url);
        } catch (error) { reject(error); }
      });
    });
    return {
      client: new Engram(endpoint, token),
      close: async () => {
        child.stdin.end();
        const timeout = setTimeout(() => child.kill('SIGKILL'), 6000);
        try { await stopped; } finally { clearTimeout(timeout); }
      }
    };
  } catch (error) {
    child.kill();
    throw error;
  } finally { lines.close(); }
}
