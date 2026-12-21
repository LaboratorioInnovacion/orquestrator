import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { Store } from '../../packages/database/store.ts';

export async function isolatedDatabase() {
  const directory = await mkdtemp(join(tmpdir(), 'orquestrator-test-'));
  const path = join(directory, 'test.sqlite');
  const store = new Store(path);
  return {store, path, async close() { await store.close(); await rm(directory, {recursive: true}); }};
}
