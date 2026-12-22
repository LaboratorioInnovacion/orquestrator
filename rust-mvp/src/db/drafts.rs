use super::{
    Db, Result,
    projects::{Plan, Project, insert_project},
    record_start,
};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftRequest {
    pub title: String,
    pub objective: String,
}

#[derive(Serialize)]
pub struct Draft {
    pub id: String,
    pub title: String,
    pub objective: String,
    pub state: String,
    pub error: Option<String>,
    pub project: Option<String>,
    pub plan: Option<Plan>,
}

#[derive(Serialize)]
pub struct DraftSummary {
    pub id: String,
    pub title: String,
}

impl Db {
    pub fn start_draft(
        &self,
        run: &str,
        request: &DraftRequest,
        prompt: &str,
        model: &str,
    ) -> Result<()> {
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let session = Uuid::new_v4().to_string();
        tx.execute(
            "INSERT INTO sessions VALUES(?1,?2)",
            params![session, request.title],
        )?;
        record_start(&tx, run, &session, prompt, model)?;
        tx.execute(
            "INSERT INTO plan_drafts(run,session,title,objective) VALUES(?1,?2,?3,?4)",
            params![run, session, request.title, request.objective],
        )?;
        tx.commit()
    }

    pub fn drafts(&self) -> Result<Vec<DraftSummary>> {
        let conn = self.0.lock().unwrap();
        conn.prepare(
            "SELECT run,title FROM plan_drafts WHERE project IS NULL ORDER BY rowid DESC LIMIT 100",
        )?
        .query_map([], |r| {
            Ok(DraftSummary {
                id: r.get(0)?,
                title: r.get(1)?,
            })
        })?
        .collect()
    }

    pub fn draft(&self, id: &str) -> Result<Option<Draft>> {
        self.0
            .lock()
            .unwrap()
            .query_row(
                "
            SELECT d.run,d.title,d.objective,r.state,r.error,d.project,r.answer
            FROM plan_drafts d JOIN runs r ON r.id=d.run WHERE d.run=?1
        ",
                [id],
                |row| {
                    let state: String = row.get(3)?;
                    let plan = if state == "completed" {
                        let json: String = row.get(6)?;
                        Some(serde_json::from_str(&json).map_err(|error| {
                            rusqlite::Error::FromSqlConversionFailure(
                                6,
                                rusqlite::types::Type::Text,
                                Box::new(error),
                            )
                        })?)
                    } else {
                        None
                    };
                    Ok(Draft {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        objective: row.get(2)?,
                        state,
                        error: row.get(4)?,
                        project: row.get(5)?,
                        plan,
                    })
                },
            )
            .optional()
    }

    pub fn publish_draft(&self, id: &str, plan: Plan) -> Result<Option<Project>> {
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let draft = tx
            .query_row(
                "
            SELECT d.project FROM plan_drafts d JOIN runs r ON r.id=d.run
            WHERE d.run=?1 AND r.state='completed'
        ",
                [id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?;
        let Some(draft) = draft else {
            return Ok(None);
        };
        if let Some(project) = draft {
            return tx
                .query_row(
                    "SELECT id,title,objective,active FROM projects WHERE id=?1",
                    [project],
                    super::projects::project_row,
                )
                .optional();
        }
        let project = insert_project(&tx, plan)?;
        tx.execute(
            "UPDATE plan_drafts SET project=?2 WHERE run=?1",
            params![id, project.id],
        )?;
        tx.commit()?;
        Ok(Some(project))
    }
}
