use super::{Db, Result};
use rusqlite::{OptionalExtension, Row, params};
use serde::Serialize;

#[derive(Serialize)]
pub struct ImprovementTask {
    pub id: String,
    pub repository: String,
    pub objective: String,
    pub acceptance: String,
    pub directory: String,
    pub branch: String,
    pub base_commit: String,
    pub created_at: String,
    pub check_state: Option<String>,
}

#[derive(Serialize)]
pub struct ImprovementCheck {
    pub id: String,
    pub state: String,
    pub output: String,
    pub truncated: bool,
    pub started_at: String,
    pub finished_at: Option<String>,
}

const TASK_QUERY: &str = "SELECT id,repository,objective,acceptance,directory,branch,base_commit,created_at,
    (SELECT state FROM improvement_checks WHERE task=improvement_tasks.id ORDER BY rowid DESC LIMIT 1)
    FROM improvement_tasks";

fn task_row(row: &Row<'_>) -> Result<ImprovementTask> {
    Ok(ImprovementTask {
        id: row.get(0)?,
        repository: row.get(1)?,
        objective: row.get(2)?,
        acceptance: row.get(3)?,
        directory: row.get(4)?,
        branch: row.get(5)?,
        base_commit: row.get(6)?,
        created_at: row.get(7)?,
        check_state: row.get(8)?,
    })
}

impl Db {
    pub fn improvement_tasks(&self) -> Result<Vec<ImprovementTask>> {
        self.0
            .lock()
            .unwrap()
            .prepare(&format!("{TASK_QUERY} ORDER BY rowid DESC LIMIT 100"))?
            .query_map([], task_row)?
            .collect()
    }

    pub fn improvement_task(&self, id: &str) -> Result<Option<ImprovementTask>> {
        self.0
            .lock()
            .unwrap()
            .query_row(&format!("{TASK_QUERY} WHERE id=?1"), [id], task_row)
            .optional()
    }

    pub fn add_improvement(&self, task: &ImprovementTask) -> Result<()> {
        self.0.lock().unwrap().execute(
            "INSERT INTO improvement_tasks(id,repository,objective,acceptance,directory,branch,base_commit)
             VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![task.id,task.repository,task.objective,task.acceptance,task.directory,task.branch,task.base_commit],
        )?;
        Ok(())
    }

    pub fn latest_improvement_check(&self, task: &str) -> Result<Option<ImprovementCheck>> {
        self.0
            .lock()
            .unwrap()
            .query_row(
                "SELECT id,state,output,truncated,started_at,finished_at FROM improvement_checks
             WHERE task=?1 ORDER BY rowid DESC LIMIT 1",
                [task],
                |row| {
                    let output: Vec<u8> = row.get(2)?;
                    Ok(ImprovementCheck {
                        id: row.get(0)?,
                        state: row.get(1)?,
                        output: String::from_utf8_lossy(&output).into_owned(),
                        truncated: row.get(3)?,
                        started_at: row.get(4)?,
                        finished_at: row.get(5)?,
                    })
                },
            )
            .optional()
    }

    pub fn start_improvement_check(&self, id: &str, task: &str) -> Result<()> {
        self.0.lock().unwrap().execute(
            "INSERT INTO improvement_checks(id,task,state) VALUES(?1,?2,'running')",
            params![id, task],
        )?;
        Ok(())
    }

    pub fn append_improvement_output(&self, id: &str, bytes: &[u8], truncated: bool) -> Result<()> {
        self.0.lock().unwrap().execute(
            "UPDATE improvement_checks SET output=CAST(output||?2 AS BLOB), truncated=?3
             WHERE id=?1 AND state='running'",
            params![id, bytes, truncated],
        )?;
        Ok(())
    }

    pub fn finish_improvement_check(&self, id: &str, state: &str) -> Result<()> {
        self.0.lock().unwrap().execute(
            "UPDATE improvement_checks SET state=?2, finished_at=CURRENT_TIMESTAMP
             WHERE id=?1 AND state='running'",
            params![id, state],
        )?;
        Ok(())
    }
}
