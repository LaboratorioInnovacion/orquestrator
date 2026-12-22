import {test} from 'node:test';
import assert from 'node:assert/strict';
import {inputBytes, modelContext} from '../../services/runtime/context.ts';
import type {ChatMessage} from '../../services/runtime/model.ts';

test('context compaction preserves the objective and the latest tool exchange', () => {
  const messages: ChatMessage[] = [
    {role:'system',content:'Only approved tools'},
    {role:'user',content:'Objetivo y criterios'},
    {role:'assistant',tool_calls:[{id:'older',type:'function',function:{name:'write_file',arguments:'x'.repeat(4000)}}]},
    {role:'tool',tool_call_id:'older',content:'large result'.repeat(1000)},
    {role:'assistant',tool_calls:[{id:'latest',type:'function',function:{name:'read_file',arguments:'{}'}}]},
    {role:'tool',tool_call_id:'latest',content:'Información relevante '.repeat(1000)},
  ];
  const before = structuredClone(messages);
  const context = modelContext(messages, [], 1400, '\nNota del proyecto. ' + 'x'.repeat(2000));
  assert.ok(context);
  assert.ok(inputBytes(context, []) <= 1400);
  assert.match(context[1].content!, /Objetivo y criterios/);
  assert.match(context[1].content!, /write_file/);
  assert.equal(context[2].tool_calls?.[0].id, 'latest');
  assert.equal(context[3].tool_call_id, 'latest');
  assert.match(context[3].content!, /Información relevante/);
  assert.deepEqual(messages, before);
});

test('context refuses to truncate the objective to fit', () => {
  assert.equal(modelContext([{role:'system',content:'Rules'}, {role:'user',content:'x'.repeat(900)}], [], 850, ''), undefined);
});
