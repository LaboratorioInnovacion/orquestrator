import type { ChatMessage, ToolSpec } from './model.ts';

export function inputBytes(messages: ChatMessage[], tools: ToolSpec[]) {
  return Buffer.byteLength(JSON.stringify({messages, tools})) + 512;
}

export function excerpt(text: string, bytes: number) {
  const data = Buffer.from(text);
  if (data.length <= bytes) return text;
  return data.subarray(0, bytes).toString().replace(/\uFFFD$/, '') + ' [extracto]';
}

/** Fit provider input without changing the transcript or splitting tool exchanges. */
export function modelContext(
  transcript: ChatMessage[], tools: ToolSpec[], limit: number, background: string
): ChatMessage[] | undefined {
  const [system, user, ...history] = transcript;
  const render = (userContent: string, recent: ChatMessage[]) =>
    [system, {...user, content: userContent}, ...recent];
  const goal = user.content ?? '';
  function includeBackground(base: string, recent: ChatMessage[]) {
    let best = render(base, recent);
    let low = 0;
    let high = Buffer.byteLength(background);
    while (low < high) {
      const size = Math.ceil((low + high) / 2);
      const candidate = render(base + excerpt(background, size), recent);
      if (inputBytes(candidate, tools) <= limit) {
        best = candidate;
        low = size;
      } else high = size - 1;
    }
    return best;
  }
  const full = render(goal + background, history);
  if (inputBytes(full, tools) <= limit) return full;

  const exchanges: ChatMessage[][] = [];
  for (const message of history) {
    if (message.role === 'assistant' || !exchanges.length) exchanges.push([]);
    exchanges.at(-1)!.push(message);
  }

  for (const maxOutput of [Infinity, 768, 192, 64]) {
    const compact = (message: ChatMessage) => message.role === 'tool' && message.content
      ? {...message, content: excerpt(message.content, maxOutput)}
      : message;
    const recent = exchanges.flatMap(exchange => exchange.map(compact));
    const rendered = render(goal, recent);
    if (inputBytes(rendered, tools) <= limit) return includeBackground(goal, recent);
  }

  // Preserve the latest exchange, including the reply for each tool call. Earlier
  // calls stay represented as a short action log and remain in the SQLite checkpoint.
  const older = exchanges.slice(0, -1).flat();
  const calls = older.flatMap(message => message.tool_calls ?? []).map(call => call.function.name);
  const names = [...new Set(calls)].slice(0, 16).join(', ');
  const note = older.length
    ? '\nHistorial anterior omitido por espacio. Las herramientas ya llamadas fueron: ' +
      (names || 'ninguna') + '. No repitas una acción anterior solo porque su resultado ya no está incluido.'
    : '';
  const latest = (exchanges.at(-1) ?? []).map(message =>
    message.role === 'tool' && message.content ? {...message, content: excerpt(message.content, 64)} : message);
  const minimum = render(goal + note, latest);
  return inputBytes(minimum, tools) <= limit ? includeBackground(goal + note, latest) : undefined;
}
