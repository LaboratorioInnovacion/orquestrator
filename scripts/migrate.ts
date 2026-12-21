import { Store } from '../packages/database/store.ts';
const store = new Store(process.env.SQLITE_PATH || './data/orquestrator.sqlite');
try { await store.migrate(); console.log('Migraciones aplicadas.'); }
finally { await store.close(); }
