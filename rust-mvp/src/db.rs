pub mod drafts;
pub mod improvement;
pub mod memory;
pub mod projects;
pub mod servers;

use crate::{chat_images::Image, servers::ChatPatchReport};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::{path::Path, sync::Mutex};
use uuid::Uuid;

pub type Result<T> = rusqlite::Result<T>;

#[derive(Serialize)]
pub struct Session {
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
}

pub struct ChatFolder {
    pub directory: String,
    pub server_id: Option<String>,
}

#[derive(Serialize)]
pub struct ChatActivity {
    #[serde(flatten)]
    session: Session,
    last_run: Option<String>,
    last_state: Option<String>,
}

#[derive(Serialize)]
pub struct Run {
    pub id: String,
    pub session: String,
    pub state: String,
    pub prompt: String,
    pub answer: String,
    pub error: Option<String>,
    pub model: String,
    pub image_count: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patches: Option<ChatPatchReport>,
}

#[derive(Serialize)]
pub struct Event {
    pub seq: i64,
    pub kind: String,
    pub text: String,
}

pub struct Db(Mutex<Connection>);

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        let connection = Connection::open(path)?;
        connection.execute_batch("
            PRAGMA journal_mode=WAL;
            PRAGMA foreign_keys=ON;
            PRAGMA busy_timeout=3000;
            CREATE TABLE IF NOT EXISTS sessions (
                id TEXT PRIMARY KEY, title TEXT NOT NULL
            ) STRICT;
            CREATE TABLE IF NOT EXISTS runs (
                id TEXT PRIMARY KEY, session TEXT NOT NULL REFERENCES sessions(id),
                prompt TEXT NOT NULL, answer TEXT NOT NULL DEFAULT '',
                state TEXT NOT NULL CHECK(state IN ('running','completed','cancelled','failed','interrupted')),
                error TEXT, model TEXT NOT NULL
            ) STRICT;
            CREATE UNIQUE INDEX IF NOT EXISTS run_in_progress ON runs(session) WHERE state='running';
            CREATE INDEX IF NOT EXISTS chat_runs_by_session ON runs(session);
            CREATE TABLE IF NOT EXISTS events (
                seq INTEGER PRIMARY KEY, run TEXT NOT NULL REFERENCES runs(id), kind TEXT NOT NULL, text TEXT NOT NULL
            ) STRICT;
            CREATE INDEX IF NOT EXISTS run_events ON events(run,seq);
            CREATE TABLE IF NOT EXISTS chat_images (
                run TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
                slot INTEGER NOT NULL CHECK(slot BETWEEN 0 AND 3),
                mime TEXT NOT NULL CHECK(mime IN ('image/png','image/jpeg','image/webp')),
                bytes BLOB NOT NULL,
                PRIMARY KEY(run,slot)
            ) STRICT;
            CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
            CREATE TABLE IF NOT EXISTS chat_models (
                session TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
                model TEXT NOT NULL
            ) STRICT;
            BEGIN;
            INSERT INTO events(run,kind,text)
                SELECT id,'interrupted','El daemon se reinició. Podés volver a enviar el mensaje.' FROM runs WHERE state='running';
            UPDATE runs SET state='interrupted',error='El daemon se reinició. Podés volver a enviar el mensaje.' WHERE state='running';
            COMMIT;
        ")?;
        connection.execute_batch(include_str!("db/projects.sql"))?;
        connection.execute_batch(include_str!("db/memory.sql"))?;
        connection.execute_batch(include_str!("db/servers.sql"))?;
        connection.execute_batch(include_str!("db/improvement.sql"))?;
        // Keep the exact saved server ID even if the server is deleted. The
        // separate SSH binding still controls authorization for live operations.
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS chat_folders (
                session TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
                directory TEXT NOT NULL,
                server_id TEXT
            ) STRICT;",
        )?;
        Ok(Self(Mutex::new(connection)))
    }

    pub fn list(&self) -> Result<Vec<ChatActivity>> {
        let conn = self.0.lock().unwrap();
        conn.prepare("SELECT s.id,s.title,r.id,r.state,COALESCE(folder.server_id,binding.server_id),
                   project_binding.project,folder.directory FROM sessions s
            LEFT JOIN chat_server_bindings binding ON binding.session=s.id
            LEFT JOIN chat_project_bindings project_binding ON project_binding.session=s.id
            LEFT JOIN chat_folders folder ON folder.session=s.id
            LEFT JOIN runs r ON r.rowid=(SELECT rowid FROM runs WHERE session=s.id ORDER BY rowid DESC LIMIT 1)
            WHERE NOT EXISTS (SELECT 1 FROM tasks WHERE session=s.id)
              AND NOT EXISTS (SELECT 1 FROM plan_drafts WHERE session=s.id)
            ORDER BY s.rowid DESC LIMIT 250")?
            .query_map([], |row| {
                Ok(ChatActivity {
                    session: Session {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        server_id: row.get(4)?,
                        project_id: row.get(5)?,
                        directory: row.get(6)?,
                    },
                    last_run: row.get(2)?,
                    last_state: row.get(3)?,
                })
            })?
            .collect()
    }

    pub fn create(
        &self,
        title: String,
        server_id: Option<String>,
        project_id: Option<String>,
        directory: Option<String>,
    ) -> Result<Option<Session>> {
        let id = Uuid::new_v4().to_string();
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute("INSERT INTO sessions VALUES(?1,?2)", params![id, title])?;
        if let Some(server) = &server_id {
            let inserted = tx.execute(
                "INSERT INTO chat_server_bindings(session,server_id) SELECT ?1,id FROM ssh_servers WHERE id=?2",
                params![id, server],
            )?;
            if inserted == 0 {
                return Ok(None);
            }
        }
        if let Some(project) = &project_id {
            let inserted = tx.execute(
                "INSERT INTO chat_project_bindings(session,project) SELECT ?1,id FROM projects WHERE id=?2",
                params![id, project],
            )?;
            if inserted == 0 {
                return Ok(None);
            }
        }
        if let Some(path) = &directory {
            tx.execute(
                "INSERT INTO chat_folders(session,directory,server_id) VALUES(?1,?2,?3)",
                params![id, path, server_id],
            )?;
        }
        tx.commit()?;
        Ok(Some(Session {
            id,
            title,
            server_id,
            project_id,
            directory,
        }))
    }

    pub fn chat_folder(&self, session: &str) -> Result<Option<ChatFolder>> {
        self.0
            .lock()
            .unwrap()
            .query_row(
                "SELECT directory,server_id FROM chat_folders WHERE session=?1",
                [session],
                |row| {
                    Ok(ChatFolder {
                        directory: row.get(0)?,
                        server_id: row.get(1)?,
                    })
                },
            )
            .optional()
    }

    pub fn exists(&self, session: &str) -> Result<bool> {
        self.0.lock().unwrap().query_row(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1 AND NOT EXISTS (SELECT 1 FROM tasks WHERE session=?1) AND NOT EXISTS (SELECT 1 FROM plan_drafts WHERE session=?1))",
            [session],
            |row| row.get(0),
        )
    }

    pub fn history(&self, session: &str) -> Result<Vec<Run>> {
        let conn = self.0.lock().unwrap();
        let mut runs: Vec<Run> = conn.prepare(
            "SELECT id,session,state,prompt,answer,error,model,
                (SELECT COUNT(*) FROM chat_images WHERE run=runs.id),
                (SELECT snapshot FROM chat_patch_reports WHERE run=runs.id) FROM runs WHERE session=?1 ORDER BY rowid DESC LIMIT 100"
        )?.query_map([session], run_row)?.collect::<Result<_>>()?;
        runs.reverse();
        Ok(runs)
    }

    pub fn run(&self, id: &str) -> Result<Option<Run>> {
        self.0
            .lock()
            .unwrap()
            .query_row(
                "SELECT id,session,state,prompt,answer,error,model,
                (SELECT COUNT(*) FROM chat_images WHERE run=runs.id),
                (SELECT snapshot FROM chat_patch_reports WHERE run=runs.id) FROM runs WHERE id=?1",
                [id],
                run_row,
            )
            .optional()
    }

    pub fn start(
        &self,
        id: &str,
        session: &str,
        prompt: &str,
        model: &str,
        images: &[Image],
    ) -> Result<()> {
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        record_start(&tx, id, session, prompt, model)?;
        for (slot, image) in images.iter().enumerate() {
            tx.execute(
                "INSERT INTO chat_images(run,slot,mime,bytes) VALUES(?1,?2,?3,?4)",
                params![id, slot, image.mime, image.bytes],
            )?;
        }
        tx.commit()
    }

    pub fn chat_image(&self, id: &str, slot: u8) -> Result<Option<Image>> {
        self.0
            .lock()
            .unwrap()
            .query_row(
                "SELECT mime,bytes FROM chat_images WHERE run=?1 AND slot=?2",
                params![id, slot],
                |row| {
                    Ok(Image {
                        mime: row.get(0)?,
                        bytes: row.get(1)?,
                    })
                },
            )
            .optional()
    }

    pub fn delta(&self, id: &str, text: &str) -> Result<()> {
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let active = tx.execute(
            "UPDATE runs SET answer=answer||?2 WHERE id=?1 AND state='running'",
            params![id, text],
        )?;
        if active > 0 {
            tx.execute(
                "INSERT INTO events(run,kind,text) VALUES(?1,'delta',?2)",
                params![id, text],
            )?;
        }
        tx.commit()
    }

    pub fn finish(&self, id: &str, state: &str, text: Option<&str>) -> Result<()> {
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let changed = tx.execute(
            "UPDATE runs SET state=?2,
            answer=CASE WHEN ?2='completed' THEN COALESCE(?3,answer) ELSE answer END,
            error=CASE WHEN ?2='completed' THEN NULL ELSE ?3 END
            WHERE id=?1 AND state='running'",
            params![id, state, text],
        )?;
        if changed > 0 {
            tx.execute(
                "INSERT INTO events(run,kind,text) VALUES(?1,?2,?3)",
                params![id, state, text.unwrap_or("")],
            )?;
        }
        tx.commit()
    }

    pub fn events(&self, run: &str, after: i64) -> Result<Vec<Event>> {
        let conn = self.0.lock().unwrap();
        conn.prepare(
            "SELECT seq,kind,text FROM events WHERE run=?1 AND seq>?2 ORDER BY seq LIMIT 128",
        )?
        .query_map(params![run, after], |row| {
            Ok(Event {
                seq: row.get(0)?,
                kind: row.get(1)?,
                text: row.get(2)?,
            })
        })?
        .collect()
    }

    pub fn model(&self) -> Result<Option<String>> {
        self.0
            .lock()
            .unwrap()
            .query_row("SELECT value FROM settings WHERE key='model'", [], |row| {
                row.get(0)
            })
            .optional()
    }

    pub fn select(&self, model: &str) -> Result<()> {
        self.0.lock().unwrap().execute(
            "INSERT INTO settings VALUES('model',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [model]
        )?;
        Ok(())
    }

    pub fn chat_model(&self, session: &str) -> Result<Option<String>> {
        self.0
            .lock()
            .unwrap()
            .query_row(
                "SELECT model FROM chat_models WHERE session=?1",
                [session],
                |row| row.get(0),
            )
            .optional()
    }

    pub fn select_chat_model(&self, session: &str, model: &str) -> Result<()> {
        self.0.lock().unwrap().execute(
            "INSERT INTO chat_models VALUES(?1,?2)
             ON CONFLICT(session) DO UPDATE SET model=excluded.model",
            params![session, model],
        )?;
        Ok(())
    }
}

fn run_row(row: &rusqlite::Row<'_>) -> Result<Run> {
    Ok(Run {
        id: row.get(0)?,
        session: row.get(1)?,
        state: row.get(2)?,
        prompt: row.get(3)?,
        answer: row.get(4)?,
        error: row.get(5)?,
        model: row.get(6)?,
        image_count: row.get(7)?,
        patches: row
            .get::<_, Option<String>>(8)?
            .map(|raw| serde_json::from_str(&raw))
            .transpose()
            .map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    8,
                    rusqlite::types::Type::Text,
                    Box::new(error),
                )
            })?,
    })
}

fn record_start(tx: &Connection, id: &str, session: &str, prompt: &str, model: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO runs(id,session,state,prompt,model) VALUES(?1,?2,'running',?3,?4)",
        params![id, session, prompt, model],
    )?;
    tx.execute(
        "INSERT INTO events(run,kind,text) VALUES(?1,'running','')",
        [id],
    )?;
    Ok(())
}
