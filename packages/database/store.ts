import { DatabaseSync, type SQLInputValue } from 'node:sqlite';
import { mkdirSync } from 'node:fs';
import { dirname } from 'node:path';
import { readFile } from 'node:fs/promises';
import { randomUUID, createHash } from 'node:crypto';
import type { Plan } from '../contracts/plan.ts';
export const id = () => randomUUID();
export const hash = (content: string) => createHash('sha256').update(content).digest('hex');
export class Conflict extends Error {}
export class Missing extends Error {}
const jsonColumns = new Set(['definition', 'criteria', 'depends_on', 'review', 'checkpoint', 'payload', 'action', 'plan']);
const booleanColumns = new Set(['paused', 'usage_estimated']);
const stringIntegerColumns = new Set(['token_limit', 'reserved', 'consumed', 'sequence', 'cursor']);

type QueryResult = { rows: Record<string, any>[]; rowCount: number };
export interface Transaction {
  query(sql: string, values?: unknown[]): QueryResult;
  exec(sql: string): void;
}

export class Store {
  private readonly db: DatabaseSync;
  private queue: Promise<void> = Promise.resolve();

  constructor(path: string) {
    if (path !== ':memory:') mkdirSync(dirname(path), { recursive: true, mode: 0o700 });
    this.db = new DatabaseSync(path);
    this.db.exec('PRAGMA busy_timeout = 5000; PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON');
    // Normalize timestamps to UTC ISO text so lexical comparisons retain chronology.
    this.db.function('utc_now', { varargs: true }, (seconds = 0) =>
      new Date(Date.now() + Number(seconds) * 1000).toISOString());
  }

  private enqueue<T>(fn: () => T | Promise<T>): Promise<T> {
    const result = this.queue.then(fn);
    this.queue = result.then(() => {}, () => {});
    return result;
  }

  private execute(sql: string, values: unknown[] = []): QueryResult {
    const statement = this.db.prepare(sql);
    const parameters = Object.fromEntries(values.map((value, index) => [
      '$' + (index + 1), typeof value === 'boolean' ? Number(value) : value as SQLInputValue
    ]));
    if (!statement.columns().length) {
      return { rows: [], rowCount: Number(statement.run(parameters).changes) };
    }
    const rows = statement.all(parameters).map(row => {
      const decoded: Record<string, any> = {};
      for (const [key, value] of Object.entries(row)) {
        if (value === null) decoded[key] = null;
        else if (jsonColumns.has(key)) decoded[key] = JSON.parse(String(value));
        else if (booleanColumns.has(key)) decoded[key] = Boolean(value);
        else if (stringIntegerColumns.has(key)) decoded[key] = String(value);
        else decoded[key] = value;
      }
      return decoded;
    });
    return { rows, rowCount: rows.length };
  }

  query(sql: string, values?: unknown[]) {
    return this.enqueue(() => this.execute(sql, values));
  }

  close() {
    return this.enqueue(() => this.db.close());
  }

  async migrate() {
    const migrations = ['001-initial.sql', '002-chat.sql', '003-chat-settings.sql'];
    const scripts = await Promise.all(migrations.map(file =>
      readFile(new URL(file, import.meta.url), 'utf8')));
    await this.tx(async c => {
      c.exec("CREATE TABLE IF NOT EXISTS schema_migrations(version integer PRIMARY KEY, checksum text NOT NULL, applied_at TEXT NOT NULL)");
      for (const [index, sql] of scripts.entries()) {
        const version = index + 1;
        const checksum = hash(sql);
        const migration = c.query('SELECT checksum FROM schema_migrations WHERE version=$1', [version]).rows[0];
        if (migration && migration.checksum !== checksum) throw new Error('La migración aplicada cambió.');
        if (!migration) {
          c.exec(sql);
          c.query('INSERT INTO schema_migrations(version,checksum,applied_at) VALUES($1,$2,utc_now())', [version,checksum]);
        }
      }
    });
  }

  tx<T>(fn: (c: Transaction) => Promise<T>): Promise<T> {
    return this.enqueue(async () => {
      // Reserve the write lock before reading so competing processes cannot claim the same work.
      this.db.exec('BEGIN IMMEDIATE');
      try {
        const result = await fn({ query: this.execute.bind(this), exec: sql => this.db.exec(sql) });
        this.db.exec('COMMIT');
        return result;
      } catch (error) {
        this.db.exec('ROLLBACK');
        throw error;
      }
    });
  }
  async event(c: Transaction, type: string, projectId: string | null, taskId: string | null, payload: unknown = {}) {

    await c.query('INSERT INTO events(id,project_id,task_id,type,payload) VALUES($1,$2,$3,$4,$5)',
      [id(), projectId, taskId, type, JSON.stringify(payload)]);
  }
  async audit(c: Transaction, operation: string, projectId: string, payload: unknown = {}) {
    await c.query('INSERT INTO audit(id,actor,operation,project_id,payload) VALUES($1,$2,$3,$4,$5)',
      [id(), 'owner', operation, projectId, JSON.stringify(payload)]);
  }
  async request(input: { source: string; externalId: string; name: string; objective: string; tokenLimit: number; planAutomatically?: boolean }) {
    return this.tx(async c => {

      const bodyHash = hash(JSON.stringify(input));
      const previous = (await c.query('SELECT * FROM requests WHERE source=$1 AND external_id=$2', [input.source, input.externalId])).rows[0];
      if (previous) {
        if (previous.body_hash !== bodyHash) throw new Conflict('Idempotency key reutilizada con otro contenido.');
        return { projectId: previous.project_id, duplicate: true };
      }
      const projectId = id();
      await c.query('INSERT INTO projects(id,name,objective,token_limit) VALUES($1,$2,$3,$4)', [projectId,input.name,input.objective,input.tokenLimit]);
      await c.query('INSERT INTO requests(id,source,external_id,body_hash,project_id) VALUES($1,$2,$3,$4,$5)',
        [id(),input.source,input.externalId,bodyHash,projectId]);
      await this.event(c,'request.accepted',projectId,null);
      if(input.planAutomatically) await this.insertPlan(c,projectId,{
        objective:input.objective,revision:1,
        tasks:[{key:'plan-objective',role:'coordinator',dependsOn:[],deliverable:'proposed-plan.json',criteria:['Plan válido con tareas, dependencias y criterios verificables; usar propose_plan.']}]
      });
      await this.audit(c,'request.create',projectId);
      return { projectId, duplicate: false };
    });
  }
  async savePlan(projectId: string, plan: Plan) {
    return this.tx(async c => {
      const project = (await c.query('SELECT * FROM projects WHERE id=$1',[projectId])).rows[0];
      if (!project) throw new Missing('Proyecto inexistente.');
      const last = Number((await c.query('SELECT COALESCE(MAX(revision),0) AS revision FROM plans WHERE project_id=$1',[projectId])).rows[0].revision);
      if (plan.revision !== last + 1) throw new Conflict(`Se esperaba revisión ${last+1}.`);
      const active = await c.query("SELECT id FROM tasks WHERE project_id=$1 AND status NOT IN ('completed','cancelled','failed','blocked') LIMIT 1",[projectId]);
      if (active.rowCount) throw new Conflict('Cerrar o cancelar el plan anterior antes de registrar otra revisión.');
      return this.insertPlan(c,projectId,plan);
    });
  }
  async insertPlan(c: Transaction, projectId: string, plan: Plan) {
    const planId = id();
    await c.query('INSERT INTO plans(id,project_id,revision,definition) VALUES($1,$2,$3,$4)',[planId,projectId,plan.revision,JSON.stringify(plan)]);
    for (const task of plan.tasks) {
      const taskId = id();
      await c.query('INSERT INTO tasks(id,project_id,plan_id,key,role,instructions,criteria,depends_on,workspace) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)',
        [taskId,projectId,planId,task.key,task.role,`${plan.objective}\nEntregable: ${task.deliverable}`,JSON.stringify(task.criteria),JSON.stringify(task.dependsOn),`${projectId}/${taskId}`]);
    }
    await this.event(c,'plan.created',projectId,null,{planId,revision:plan.revision});
    await this.audit(c,'plan.create',projectId,{planId});
    return {planId};
  }
  async snapshot(projectId: string) {
    return this.tx(async c => {

      const project = (await c.query('SELECT * FROM projects WHERE id=$1',[projectId])).rows[0];
      if (!project) throw new Missing('Proyecto inexistente.');
      const tasks = (await c.query('SELECT * FROM tasks WHERE project_id=$1 ORDER BY created_at,id',[projectId])).rows;
      const plans = (await c.query('SELECT * FROM plans WHERE project_id=$1 ORDER BY revision',[projectId])).rows;
      const cursor = (await c.query('SELECT COALESCE(MAX(sequence),0) AS cursor FROM events')).rows[0].cursor;
      return {project,tasks,plans,cursor};
    });
  }
}
