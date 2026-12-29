use super::{Db, Result, Session};
use crate::memory::Sanitized;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use uuid::Uuid;

#[derive(Serialize)]
pub struct Hit {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub excerpt: String,
}

#[derive(Serialize)]
pub struct Observation {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
    pub updated_at: String,
    pub source: Option<Session>,
}

#[derive(Serialize)]
pub struct Summary {
    pub project: String,
    pub title: String,
    pub content: String,
}

#[derive(Serialize)]
pub struct ChatContext {
    pub project_id: String,
    pub project_title: String,
    pub summary: Option<ContextSummary>,
}

#[derive(Serialize)]
pub struct ContextSummary {
    pub id: String,
    pub title: String,
    pub content: String,
}

#[derive(Serialize)]
pub struct ProfileSnapshot {
    pub name: String,
    pub version: String,
    pub hash: String,
    pub policy: serde_json::Value,
    pub memory_ids: Vec<String>,
}

impl Db {
    pub fn project_exists(&self, id: &str) -> Result<bool> {
        self.0.lock().unwrap().query_row(
            "SELECT EXISTS(SELECT 1 FROM projects WHERE id=?1)",
            [id],
            |row| row.get(0),
        )
    }

    pub fn add_memory(&self, project: &str, item: Sanitized) -> Result<Observation> {
        let id = Uuid::new_v4().to_string();
        let tags = serde_json::to_string(&item.tags).expect("etiquetas serializables");
        let conn = self.0.lock().unwrap();
        conn.query_row(
            "
            INSERT INTO memory_observations(id,project,kind,title,content,tags)
            VALUES(?1,?2,?3,?4,?5,?6) RETURNING id,kind,title,content,tags,updated_at,NULL,NULL,NULL
        ",
            params![
                id,
                project,
                item.kind.name(),
                item.title,
                item.content,
                tags
            ],
            observation_row,
        )
    }

    pub fn edit_memory(
        &self,
        project: &str,
        id: &str,
        item: Sanitized,
    ) -> Result<Option<Observation>> {
        let tags = serde_json::to_string(&item.tags).expect("etiquetas serializables");
        self.0.lock().unwrap().query_row("
            UPDATE memory_observations SET kind=?3,title=?4,content=?5,tags=?6,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
            WHERE project=?1 AND id=?2 AND NOT EXISTS(SELECT 1 FROM session_summaries WHERE observation=?2)
            RETURNING id,kind,title,content,tags,updated_at,NULL,NULL,NULL
        ",params![project,id,item.kind.name(),item.title,item.content,tags],observation_row).optional()
    }

    pub fn remove_memory(&self, project: &str, id: &str) -> Result<bool> {
        Ok(self.0.lock().unwrap().execute(
            "DELETE FROM memory_observations WHERE project=?1 AND id=?2
             AND NOT EXISTS(SELECT 1 FROM session_summaries WHERE observation=?2)",
            params![project, id],
        )? > 0)
    }

    pub fn memory(&self, project: &str, id: &str) -> Result<Option<Observation>> {
        detail(&self.0.lock().unwrap(), project, id)
    }

    pub fn summary(&self, session: &str) -> Result<Option<Summary>> {
        self.0
            .lock()
            .unwrap()
            .query_row(
                "SELECT m.project,m.title,m.content FROM session_summaries s
             JOIN memory_observations m ON m.id=s.observation WHERE s.session=?1",
                [session],
                |row| {
                    Ok(Summary {
                        project: row.get(0)?,
                        title: row.get(1)?,
                        content: row.get(2)?,
                    })
                },
            )
            .optional()
    }

    pub fn chat_project_id(&self, session: &str) -> Result<Option<String>> {
        self.0
            .lock()
            .unwrap()
            .query_row(
                "SELECT project FROM chat_project_bindings WHERE session=?1",
                [session],
                |row| row.get(0),
            )
            .optional()
    }

    pub fn chat_context(&self, session: &str) -> Result<Option<ChatContext>> {
        self.0.lock().unwrap().query_row(
            "SELECT p.id,p.title,m.id,m.title,m.content
             FROM chat_project_bindings b JOIN projects p ON p.id=b.project
             LEFT JOIN memory_observations m ON m.rowid=(
                 SELECT candidate.rowid FROM memory_observations candidate
                 JOIN session_summaries s ON s.observation=candidate.id
                 WHERE candidate.project=p.id ORDER BY candidate.updated_at DESC,candidate.rowid DESC LIMIT 1
             )
             WHERE b.session=?1",
            [session],
            |row| {
                let summary = row.get::<_, Option<String>>(2)?.map(|id| {
                    Ok::<_, rusqlite::Error>(ContextSummary {
                        id,
                        title: row.get(3)?,
                        content: row.get(4)?,
                    })
                }).transpose()?;
                Ok(ChatContext { project_id: row.get(0)?, project_title: row.get(1)?, summary })
            },
        ).optional()
    }

    pub fn save_summary(&self, session: &str, summary: Summary) -> Result<Summary> {
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let previous: Option<String> = tx
            .query_row(
                "SELECT observation FROM session_summaries WHERE session=?1",
                [session],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(id) = previous {
            tx.execute(
                "UPDATE memory_observations SET project=?2,title=?3,content=?4,
                 updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=?1",
                params![id, summary.project, summary.title, summary.content],
            )?;
        } else {
            let id = Uuid::new_v4().to_string();
            tx.execute(
                "INSERT INTO memory_observations(id,project,kind,title,content,tags)
                 VALUES(?1,?2,'handoff',?3,?4,'[]')",
                params![id, summary.project, summary.title, summary.content],
            )?;
            tx.execute(
                "INSERT INTO session_summaries VALUES(?1,?2)",
                params![session, id],
            )?;
        }
        tx.commit()?;
        Ok(summary)
    }

    pub fn remove_summary(&self, session: &str) -> Result<()> {
        self.0.lock().unwrap().execute(
            "DELETE FROM memory_observations WHERE id=(SELECT observation FROM session_summaries WHERE session=?1)",
            [session],
        )?;
        Ok(())
    }

    pub fn recent_memory(&self, project: &str) -> Result<Vec<Hit>> {
        let conn = self.0.lock().unwrap();
        conn.prepare(
            "
            SELECT id,kind,title,substr(content,1,180) FROM memory_observations
            WHERE project=?1 ORDER BY updated_at DESC,rowid DESC LIMIT 20
        ",
        )?
        .query_map([project], hit_row)?
        .collect()
    }

    pub fn search_memory(&self, project: &str, query: &str, limit: usize) -> Result<Vec<Hit>> {
        search(&self.0.lock().unwrap(), project, query, limit)
    }

    pub fn profile_snapshot(&self, run: &str) -> Result<Option<ProfileSnapshot>> {
        self.0
            .lock()
            .unwrap()
            .query_row(
                "
            SELECT name,version,hash,policy_json,memory_ids_json FROM profile_snapshots WHERE run=?1
        ",
                [run],
                |row| {
                    Ok(ProfileSnapshot {
                        name: row.get(0)?,
                        version: row.get(1)?,
                        hash: row.get(2)?,
                        policy: decode(row, 3)?,
                        memory_ids: decode(row, 4)?,
                    })
                },
            )
            .optional()
    }
}

pub(super) fn search(
    conn: &Connection,
    project: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<Hit>> {
    conn.prepare(
        "
        SELECT m.id,m.kind,m.title,snippet(memory_fts,1,'','',' … ',24)
        FROM memory_fts JOIN memory_observations m ON m.rowid=memory_fts.rowid
        WHERE memory_fts MATCH ?2 AND m.project=?1
        ORDER BY bm25(memory_fts),m.updated_at DESC,m.rowid DESC LIMIT ?3
    ",
    )?
    .query_map(params![project, query, limit], hit_row)?
    .collect()
}

pub(super) fn detail(conn: &Connection, project: &str, id: &str) -> Result<Option<Observation>> {
    conn.query_row(
        "
        SELECT m.id,m.kind,m.title,m.content,m.tags,m.updated_at,s.id,s.title,b.project
        FROM memory_observations m LEFT JOIN session_summaries ss ON ss.observation=m.id
        LEFT JOIN sessions s ON s.id=ss.session
        LEFT JOIN chat_project_bindings b ON b.session=s.id WHERE m.project=?1 AND m.id=?2
    ",
        params![project, id],
        observation_row,
    )
    .optional()
}

fn decode<T: serde::de::DeserializeOwned>(row: &rusqlite::Row<'_>, index: usize) -> Result<T> {
    let text: String = row.get(index)?;
    serde_json::from_str(&text).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

fn hit_row(row: &rusqlite::Row<'_>) -> Result<Hit> {
    Ok(Hit {
        id: row.get(0)?,
        kind: row.get(1)?,
        title: row.get(2)?,
        excerpt: row.get(3)?,
    })
}

fn observation_row(row: &rusqlite::Row<'_>) -> Result<Observation> {
    let source = row
        .get::<_, Option<String>>(6)?
        .map(|id| {
            Ok::<_, rusqlite::Error>(Session {
                id,
                title: row.get(7)?,
                server_id: None,
                project_id: row.get(8)?,
                directory: None,
            })
        })
        .transpose()?;
    Ok(Observation {
        id: row.get(0)?,
        kind: row.get(1)?,
        title: row.get(2)?,
        content: row.get(3)?,
        tags: decode(row, 4)?,
        updated_at: row.get(5)?,
        source,
    })
}
