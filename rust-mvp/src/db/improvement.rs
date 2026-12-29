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
    pub session_id: Option<String>,
    pub test_profile: Option<String>,
}

#[derive(Serialize)]
pub struct ImprovementCheck {
    pub id: String,
    pub state: String,
    pub output: String,
    pub truncated: bool,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub proposal: Option<String>,
    pub base_commit: Option<String>,
    pub agent: bool,
}

const TASK_QUERY: &str = "SELECT id,repository,objective,acceptance,directory,branch,base_commit,created_at,
    (SELECT state FROM improvement_checks WHERE task=improvement_tasks.id ORDER BY rowid DESC LIMIT 1),
    (SELECT session FROM improvement_chats WHERE task=improvement_tasks.id),
    (SELECT profile FROM improvement_test_profiles WHERE task=improvement_tasks.id)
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
        session_id: row.get(9)?,
        test_profile: row.get(10)?,
    })
}

impl Db {
    pub fn improvement_tasks(&self, session: Option<&str>) -> Result<Vec<ImprovementTask>> {
        self.0
            .lock()
            .unwrap()
            .prepare(&format!(
                "{TASK_QUERY} WHERE ?1 IS NULL OR EXISTS
                (SELECT 1 FROM improvement_chats WHERE task=improvement_tasks.id AND session=?1)
                ORDER BY rowid DESC LIMIT 100"
            ))?
            .query_map([session], task_row)?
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
        let mut connection = self.0.lock().unwrap();
        let tx = connection.transaction()?;
        tx.execute(
            "INSERT INTO improvement_tasks(id,repository,objective,acceptance,directory,branch,base_commit)
             VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![task.id,task.repository,task.objective,task.acceptance,task.directory,task.branch,task.base_commit],
        )?;
        if let Some(session) = &task.session_id {
            tx.execute(
                "INSERT INTO improvement_chats(task,session) VALUES(?1,?2)",
                params![task.id, session],
            )?;
        }
        if let Some(profile) = &task.test_profile {
            tx.execute(
                "INSERT INTO improvement_test_profiles(task,profile) VALUES(?1,?2)",
                params![task.id, profile],
            )?;
        }
        tx.commit()
    }

    pub fn latest_improvement_check(&self, task: &str) -> Result<Option<ImprovementCheck>> {
        self.improvement_check(task, None, None, None)
    }

    pub fn improvement_check(
        &self,
        task: &str,
        proposal: Option<&str>,
        base: Option<&str>,
        check: Option<&str>,
    ) -> Result<Option<ImprovementCheck>> {
        self.0
            .lock()
            .unwrap()
            .query_row(
                "SELECT c.id,c.state,c.output,c.truncated,c.started_at,c.finished_at,p.proposal,p.base_commit,a.check_id IS NOT NULL
             FROM improvement_checks c LEFT JOIN improvement_preview_checks p ON p.check_id=c.id
             LEFT JOIN improvement_agent_checks a ON a.check_id=c.id
             WHERE c.task=?1 AND (?2 IS NULL OR p.proposal=?2)
                 AND (?3 IS NULL OR p.base_commit=?3) AND (?4 IS NULL OR c.id=?4)
             ORDER BY c.rowid DESC LIMIT 1",
                params![task, proposal, base, check],
                |row| {
                    let output: Vec<u8> = row.get(2)?;
                    Ok(ImprovementCheck {
                        id: row.get(0)?,
                        state: row.get(1)?,
                        output: String::from_utf8_lossy(&output).into_owned(),
                        truncated: row.get(3)?,
                        started_at: row.get(4)?,
                        finished_at: row.get(5)?,
                        proposal: row.get(6)?,
                        base_commit: row.get(7)?,
                        agent: row.get(8)?,
                    })
                },
            )
            .optional()
    }

    pub fn start_improvement_check(
        &self,
        id: &str,
        task: &str,
        preview: Option<(&str, &str, Option<&str>)>,
    ) -> Result<()> {
        let mut connection = self.0.lock().unwrap();
        let tx = connection.transaction()?;
        tx.execute(
            "INSERT INTO improvement_checks(id,task,state) VALUES(?1,?2,'running')",
            params![id, task],
        )?;
        if let Some((proposal, base_commit, checkpoint)) = preview {
            tx.execute(
                "INSERT INTO improvement_preview_checks(check_id,proposal,base_commit) VALUES(?1,?2,?3)",
                params![id, proposal, base_commit],
            )?;
            if let Some(checkpoint) = checkpoint {
                tx.execute(
                    "INSERT INTO improvement_agent_checks(check_id) VALUES(?1)",
                    [id],
                )?;
                tx.execute(
                    "INSERT INTO improvement_agent_progress(proposal,checkpoint) VALUES(?1,?2)",
                    params![proposal, checkpoint],
                )?;
            }
        }
        tx.commit()
    }

    pub fn append_improvement_output(&self, id: &str, bytes: &[u8], truncated: bool) -> Result<()> {
        self.0.lock().unwrap().execute(
            "UPDATE improvement_checks SET output=CAST(output||?2 AS BLOB), truncated=truncated OR ?3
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

#[derive(Clone, Serialize, serde::Deserialize)]
pub struct ImprovementChange {
    pub path: String,
    pub revision: Option<String>,
    pub replacement: String,
    pub diff: String,
}

#[derive(Serialize)]
pub struct ImprovementProposal {
    pub id: String,
    pub state: String,
    pub summary: Option<String>,
    pub changes: Vec<ImprovementChange>,
    pub error: Option<String>,
    pub created_at: String,
    pub reviewed_at: Option<String>,
    pub resumable: bool,
}

impl Db {
    pub fn latest_improvement_proposal(&self, task: &str) -> Result<Option<ImprovementProposal>> {
        self.0
            .lock()
            .unwrap()
            .query_row(
                "SELECT id,state,summary,changes,error,created_at,reviewed_at,
                state='interrupted' AND EXISTS(SELECT 1 FROM improvement_agent_progress
                                              WHERE proposal=improvement_proposals.id)
             FROM improvement_proposals WHERE task=?1 ORDER BY rowid DESC LIMIT 1",
                [task],
                |row| {
                    let changes: Option<String> = row.get(3)?;
                    let changes = changes
                        .as_deref()
                        .map(serde_json::from_str)
                        .transpose()
                        .map_err(|e| {
                            rusqlite::Error::FromSqlConversionFailure(
                                3,
                                rusqlite::types::Type::Text,
                                Box::new(e),
                            )
                        })?
                        .unwrap_or_default();
                    Ok(ImprovementProposal {
                        id: row.get(0)?,
                        state: row.get(1)?,
                        summary: row.get(2)?,
                        changes,
                        error: row.get(4)?,
                        created_at: row.get(5)?,
                        reviewed_at: row.get(6)?,
                        resumable: row.get(7)?,
                    })
                },
            )
            .optional()
    }

    pub fn improvement_agent_base(&self, proposal: &str) -> Result<Option<String>> {
        self.0
            .lock()
            .unwrap()
            .query_row(
                "SELECT p.base_commit FROM improvement_preview_checks p
             JOIN improvement_agent_checks a ON a.check_id=p.check_id WHERE p.proposal=?1",
                [proposal],
                |row| row.get(0),
            )
            .optional()
    }

    pub fn begin_improvement_proposal(&self, task: &str, id: &str) -> Result<bool> {
        self.0
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO improvement_proposals(id,task,state) SELECT ?2,?1,'generating'
             WHERE NOT EXISTS (SELECT 1 FROM improvement_proposals
                               WHERE task=?1 AND (state IN ('generating','pending','applying') OR
                                 EXISTS(SELECT 1 FROM improvement_agent_progress WHERE proposal=improvement_proposals.id)))",
                params![task, id],
            )
            .map(|changed| changed == 1)
    }

    pub fn finish_improvement_proposal(
        &self,
        id: &str,
        result: std::result::Result<(&str, &[ImprovementChange]), &str>,
    ) -> Result<()> {
        let (state, summary, changes, error) = proposal_result(result)?;
        self.0.lock().unwrap().execute(
            "UPDATE improvement_proposals SET state=?2,summary=?3,changes=?4,error=?5
             WHERE id=?1 AND state='generating'",
            params![id, state, summary, changes, error],
        )?;
        Ok(())
    }

    pub fn review_improvement_proposal(&self, task: &str, id: &str, next: &str) -> Result<bool> {
        self.0
            .lock()
            .unwrap()
            .execute(
                "UPDATE improvement_proposals SET state=?3,reviewed_at=CURRENT_TIMESTAMP
             WHERE task=?1 AND id=?2 AND state='pending'",
                params![task, id, next],
            )
            .map(|changed| changed == 1)
    }

    pub fn finish_improvement_application(
        &self,
        id: &str,
        error: Option<&str>,
        base: Option<&str>,
    ) -> Result<()> {
        let state = if error.is_none() { "applied" } else { "failed" };
        let mut connection = self.0.lock().unwrap();
        let tx = connection.transaction()?;
        let changed = tx.execute(
            "UPDATE improvement_proposals SET state=?2,error=?3 WHERE id=?1 AND state='applying'",
            params![id, state, error],
        )?;
        if changed == 1
            && error.is_none()
            && let Some(base) = base
        {
            tx.execute(
                "INSERT INTO improvement_application_bases(proposal,base_commit) VALUES(?1,?2)",
                params![id, base],
            )?;
        }
        tx.commit()
    }
}

#[derive(Serialize)]
pub struct ImprovementDelivery {
    pub branch: String,
    pub commit: String,
    pub check_id: String,
    pub prepared: bool,
}

impl Db {
    pub fn improvement_application_base(&self, proposal: &str) -> Result<Option<String>> {
        self.0
            .lock()
            .unwrap()
            .query_row(
                "SELECT base_commit FROM improvement_application_bases WHERE proposal=?1",
                [proposal],
                |row| row.get(0),
            )
            .optional()
    }

    pub fn improvement_delivery(&self, proposal: &str) -> Result<Option<ImprovementDelivery>> {
        self.0.lock().unwrap().query_row(
            "SELECT branch,commit_id,check_id,prepared FROM improvement_deliveries WHERE proposal=?1",
            [proposal],
            |row| Ok(ImprovementDelivery {
                branch: row.get(0)?,
                commit: row.get(1)?,
                check_id: row.get(2)?,
                prepared: row.get(3)?,
            }),
        ).optional()
    }

    pub fn reserve_improvement_delivery(
        &self,
        proposal: &str,
        delivery: &ImprovementDelivery,
    ) -> Result<bool> {
        self.0
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO improvement_deliveries(proposal,branch,commit_id,check_id)
             SELECT p.id,?2,?3,?4 FROM improvement_proposals p
             JOIN improvement_application_bases b ON b.proposal=p.id
             JOIN improvement_preview_checks v ON v.proposal=p.id AND v.base_commit=b.base_commit
             JOIN improvement_checks c ON c.id=v.check_id AND c.task=p.task
             WHERE p.id=?1 AND p.state='applied' AND p.reviewed_at IS NOT NULL
                AND c.id=?4 AND c.state='passed' AND c.finished_at IS NOT NULL
                AND NOT EXISTS (SELECT 1 FROM improvement_proposals newer
                                WHERE newer.task=p.task AND newer.rowid>p.rowid)
             ON CONFLICT(proposal) DO NOTHING",
                params![
                    proposal,
                    delivery.branch,
                    delivery.commit,
                    delivery.check_id
                ],
            )
            .map(|rows| rows == 1)
    }

    pub fn finish_improvement_delivery(&self, proposal: &str) -> Result<()> {
        self.0.lock().unwrap().execute(
            "UPDATE improvement_deliveries SET prepared=1 WHERE proposal=?1",
            [proposal],
        )?;
        Ok(())
    }
}

type ProposalResult<'a> = std::result::Result<(&'a str, &'a [ImprovementChange]), &'a str>;
type ProposalFields<'a> = (
    &'static str,
    Option<&'a str>,
    Option<String>,
    Option<&'a str>,
);

fn proposal_result(result: ProposalResult<'_>) -> Result<ProposalFields<'_>> {
    match result {
        Ok((summary, changes)) => Ok((
            "pending",
            Some(summary),
            Some(
                serde_json::to_string(changes)
                    .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?,
            ),
            None,
        )),
        Err(error) => Ok(("failed", None, None, Some(error))),
    }
}

pub struct SavedImprovement {
    pub check: String,
    pub revision: String,
    pub checkpoint: String,
}

impl Db {
    pub fn saved_improvement(
        &self,
        task: &str,
        proposal: &str,
    ) -> Result<Option<SavedImprovement>> {
        self.0
            .lock()
            .unwrap()
            .query_row(
                "SELECT c.id,p.base_commit,g.checkpoint
             FROM improvement_agent_progress g
             JOIN improvement_proposals d ON d.id=g.proposal
             JOIN improvement_preview_checks p ON p.proposal=d.id
             JOIN improvement_agent_checks a ON a.check_id=p.check_id
             JOIN improvement_checks c ON c.id=a.check_id
             WHERE d.task=?1 AND d.id=?2 AND d.state='interrupted' AND c.state='interrupted'",
                params![task, proposal],
                |row| {
                    Ok(SavedImprovement {
                        check: row.get(0)?,
                        revision: row.get(1)?,
                        checkpoint: row.get(2)?,
                    })
                },
            )
            .optional()
    }

    pub fn resume_improvement(&self, check: &str, proposal: &str) -> Result<bool> {
        let mut connection = self.0.lock().unwrap();
        let tx = connection.transaction()?;
        if tx.execute(
            "UPDATE improvement_proposals SET state='generating',error=NULL
             WHERE id=?1 AND state='interrupted' AND EXISTS(
                SELECT 1 FROM improvement_agent_progress WHERE proposal=?1)",
            [proposal],
        )? == 0
        {
            return Ok(false);
        }
        if tx.execute(
            "UPDATE improvement_checks SET state='running',finished_at=NULL,
                output=CAST(output||?2 AS BLOB) WHERE id=?1 AND state='interrupted'",
            params![
                check,
                "\nAgente local · reanudando desde el último paso guardado.\n"
            ],
        )? == 0
        {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }

    pub fn discard_saved_improvement(&self, task: &str, proposal: &str) -> Result<bool> {
        let mut connection = self.0.lock().unwrap();
        let tx = connection.transaction()?;
        if tx.execute(
            "UPDATE improvement_proposals SET state='discarded',error=NULL,reviewed_at=CURRENT_TIMESTAMP
             WHERE task=?1 AND id=?2 AND state='interrupted' AND EXISTS(
                SELECT 1 FROM improvement_agent_progress WHERE proposal=?2)",
            params![task, proposal],
        )? == 0 {
            return Ok(false);
        }
        tx.execute(
            "DELETE FROM improvement_agent_progress WHERE proposal=?1",
            [proposal],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn save_improvement_checkpoint(&self, proposal: &str, checkpoint: &str) -> Result<()> {
        self.0.lock().unwrap().execute(
            "UPDATE improvement_agent_progress SET checkpoint=?2 WHERE proposal=?1",
            params![proposal, checkpoint],
        )?;
        Ok(())
    }

    pub fn finish_improvement_agent(
        &self,
        check: &str,
        proposal: &str,
        check_state: &str,
        result: ProposalResult<'_>,
    ) -> Result<()> {
        let (mut state, summary, changes, error) = proposal_result(result)?;
        if check_state == "interrupted" {
            state = "interrupted";
        }
        let mut connection = self.0.lock().unwrap();
        let tx = connection.transaction()?;
        tx.execute(
            "UPDATE improvement_proposals SET state=?2,summary=?3,changes=?4,error=?5
             WHERE id=?1 AND state='generating'",
            params![proposal, state, summary, changes, error],
        )?;
        tx.execute(
            "UPDATE improvement_checks SET state=?2,finished_at=CURRENT_TIMESTAMP
             WHERE id=?1 AND state='running'",
            params![check, check_state],
        )?;
        if check_state != "interrupted" {
            tx.execute(
                "DELETE FROM improvement_agent_progress WHERE proposal=?1",
                [proposal],
            )?;
        }
        tx.commit()
    }
}
