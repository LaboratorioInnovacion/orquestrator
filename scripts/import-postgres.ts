import { readFile } from 'node:fs/promises';
import { Store } from '../packages/database/store.ts';

const tables = ['projects','requests','plans','tasks','attempts','events','artifacts','memories',
  'approvals','messages','automations','occurrences','audit'] as const;
const jsonColumns = new Set(['definition','criteria','depends_on','review','checkpoint','payload','action','plan']);

if (process.argv[2] === '--export-sql') {
  const entries = tables.map(table => `'${table}', COALESCE((SELECT json_agg(t) FROM public.${table} t), '[]'::json)`);
  console.log(`SELECT json_build_object(${entries.join(',\n')});`);
} else {
  const [source, destination] = process.argv.slice(2);
  if (!source || !destination) throw new Error('Uso: npm run db:import -- export.json ruta.sqlite');
  const data: Record<string, unknown> = JSON.parse(await readFile(source, 'utf8'));
  for (const table of tables) {
    if (!Array.isArray(data[table])) throw new Error(`Falta la tabla ${table} en el archivo exportado`);
  }
  const store = new Store(destination);
  try {
    await store.migrate();
    await store.tx(async connection => {
      for (const table of tables) {
        if (connection.query(`SELECT 1 FROM ${table} LIMIT 1`).rowCount) {
          throw new Error('La base de destino contiene datos. Indicá un archivo nuevo.');
        }
        const columns = connection.query(`PRAGMA table_info(${table})`).rows.map(row => String(row.name));
        const parameters = columns.map((_, index) => '$' + (index + 1)).join(',');
        const insert = `INSERT INTO ${table}(${columns.join(',')}) VALUES(${parameters})`;
        for (const row of data[table] as Record<string, unknown>[]) {
          const values = columns.map(column => {
            const value = row[column];
            if (value === undefined) throw new Error(`Falta la columna ${table}.${column}`);
            if (value === null) return value;
            if (column === 'paused') return true;
            if (jsonColumns.has(column)) return JSON.stringify(value);
            if (column.endsWith('_at') || column === 'lease_until') return new Date(String(value)).toISOString();
            return value;
          });
          connection.query(insert, values);
        }
      }
      const unresolved = connection.query(`UPDATE attempts SET status='needs_reconciliation'
        WHERE usage IS NULL AND status IN ('running','dispatching','waiting_approval','waiting_input','cancelling')
        RETURNING task_id`).rows;
      for (const {task_id} of unresolved) {
        connection.query("UPDATE tasks SET status='needs_reconciliation',version=version+1 WHERE id=$1", [task_id]);
      }
      const problems = connection.query('PRAGMA foreign_key_check').rows;
      if (problems.length) throw new Error('La exportación contiene referencias sin destino.');
    });
    console.log('Importación completa. Los proyectos y automatizaciones están pausados.');
  } finally { await store.close(); }
}
