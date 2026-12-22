use super::{Db, Result};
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
            VALUES(?1,?2,?3,?4,?5,?6) RETURNING id,kind,title,content,tags,updated_at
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
            WHERE project=?1 AND id=?2 RETURNING id,kind,title,content,tags,updated_at
        ",params![project,id,item.kind.name(),item.title,item.content,tags],observation_row).optional()
    }

    pub fn remove_memory(&self, project: &str, id: &str) -> Result<bool> {
        Ok(self.0.lock().unwrap().execute(
            "DELETE FROM memory_observations WHERE project=?1 AND id=?2",
            params![project, id],
        )? > 0)
    }

    pub fn memory(&self, project: &str, id: &str) -> Result<Option<Observation>> {
        detail(&self.0.lock().unwrap(), project, id)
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
    conn.query_row("
        SELECT id,kind,title,content,tags,updated_at FROM memory_observations WHERE project=?1 AND id=?2
    ",params![project,id],observation_row).optional()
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
    Ok(Observation {
        id: row.get(0)?,
        kind: row.get(1)?,
        title: row.get(2)?,
        content: row.get(3)?,
        tags: decode(row, 4)?,
        updated_at: row.get(5)?,
    })
}
