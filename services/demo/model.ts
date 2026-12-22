import { randomUUID } from 'node:crypto';
import type { ChatMessage, ModelProvider } from '../runtime/model.ts';
import type { Plan } from '../../packages/contracts/plan.ts';

export const demoObjective = 'Preparar y revisar un informe de mantenimiento para la flota de ejemplo.';

export const scheduledPlan: Plan = {
  objective: 'Preparar el resumen periódico de la flota de ejemplo.',
  revision: 1,
  tasks: [{key: 'resumen', role: 'executor', dependsOn: [], deliverable: 'resumen.md', criteria: ['Describe la revisión programada.']}]
};

function tool(name: string, args: object): ChatMessage {
  return {role: 'assistant', content: null, tool_calls: [{
    id: randomUUID(), type: 'function', function: {name, arguments: JSON.stringify(args)}
  }]};
}

export const demoModel: ModelProvider = {
  name: 'demo-determinista',
  async complete(messages, tools, _, signal) {
    signal.throwIfAborted();
    const used = new Set(messages.flatMap(message => message.tool_calls?.map(call => call.function.name) ?? []));
    const input = messages.find(message => message.role === 'user')?.content ?? '';
    if (!tools.length) {
      return {message: {role: 'assistant', content: 'Respuesta de demo: recibí tu mensaje.'}, tokens: 120};
    }
    const objective = input.split('\nCriterios:')[0];
    const context = input.split('Contexto de dependencias aceptadas y revisiones:\n')[1]?.split('\n')[0];
    const background = context ? JSON.parse(context) : {};
    let message: ChatMessage = {role: 'assistant', content: 'Entregable de demostración listo para revisión.'};
    if (tools.some(spec => spec.function.name === 'propose_plan')) {
      if (!used.has('propose_plan')) {
        const plan: Plan = {objective: objective.slice(0, 4000), revision: 1, tasks: [
          {key: 'inventario', role: 'researcher', dependsOn: [], deliverable: 'inventario.md', criteria: ['Identifica los servidores de ejemplo.']},
          {key: 'mantenimiento', role: 'executor', dependsOn: [], deliverable: 'mantenimiento.md', criteria: ['Registra la aprobación del borrador.']},
          {key: 'revision', role: 'reviewer', dependsOn: ['inventario', 'mantenimiento'], deliverable: 'revision.md', criteria: ['Revisa las dos entregas aceptadas.']}
        ]};
        message = tool('propose_plan', {plan});
      }
    } else if (objective.includes('inventario.md')) {
      if (!background.messages?.some((entry: {type: string}) => entry.type === 'answer')) {
        message = tool('request_input', {question: '¿Qué entorno querés incluir en el inventario de ejemplo?'});
      } else if (!used.has('remember')) {
        message = tool('remember', {key: 'alcance', content: 'Se confirmó el alcance del inventario.', source: 'Respuesta del propietario'});
      } else if (!used.has('write_file')) {
        const answer = background.messages.find((entry: {type: string}) => entry.type === 'answer');
        message = tool('write_file', {name: 'inventario.md', content: '# Inventario de demo\n\nAlcance: ' + answer.content});
      }
    } else if (objective.includes('mantenimiento.md')) {
      if (!background.approvals?.some((entry: {status: string}) => entry.status === 'approved')) {
        message = tool('request_approval', {action: 'Preparar borrador de mantenimiento (demo)', parameters: {scope: 'flota de ejemplo'}});
      } else if (!used.has('write_file')) {
        message = tool('write_file', {name: 'mantenimiento.md', content: '# Mantenimiento\n\nEl propietario aprobó preparar este borrador de prueba.'});
      }
    } else if (objective.includes('revision.md')) {
      if (!used.has('read_file')) {
        message = tool('read_file', {name: 'inventario.md'});
      } else if (!used.has('write_file')) {
        const names = background.dependencies.map((entry: {name: string}) => entry.name).join(', ');
        message = tool('write_file', {name: 'revision.md', content: '# Revisión\n\nEntregas aceptadas: ' + names});
      }
    } else if (!used.has('write_file')) {
      message = tool('write_file', {name: 'resumen.md', content: '# Revisión programada\n\nResumen generado para la flota de ejemplo.'});
    }
    return {message, tokens: 120};
  }
};
