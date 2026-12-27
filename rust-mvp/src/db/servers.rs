use super::{Db, Result};
use crate::servers::{
    ChatPatchReport, ChatPatchTarget, PatchInventory, PatchReport, Server, ServerInput,
};
use rusqlite::{OptionalExtension, Row, params};

const FIELDS: &str = "id,name,host,port,username,host_key,jump,last_test,tested_at";

impl Db {
    pub fn servers(&self) -> Result<Vec<Server>> {
        let conn = self.0.lock().unwrap();
        conn.prepare(&format!(
            "SELECT {FIELDS} FROM ssh_servers ORDER BY name,id"
        ))?
        .query_map([], row)?
        .collect()
    }

    pub fn server(&self, id: &str) -> Result<Option<Server>> {
        self.0
            .lock()
            .unwrap()
            .query_row(
                &format!("SELECT {FIELDS} FROM ssh_servers WHERE id=?1"),
                [id],
                row,
            )
            .optional()
    }

    pub fn save_server(&self, id: &str, server: ServerInput, edit: bool) -> Result<Option<Server>> {
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let fields = params![
            id,
            server.name,
            server.host,
            server.port,
            server.username,
            server.host_key,
            server.jump
        ];
        let statement = if edit {
            "UPDATE ssh_servers SET name=?2,host=?3,port=?4,username=?5,host_key=?6,jump=?7,
             last_test=NULL,tested_at=NULL WHERE id=?1"
        } else {
            "INSERT INTO ssh_servers(id,name,host,port,username,host_key,jump) VALUES(?1,?2,?3,?4,?5,?6,?7)"
        };
        let saved = tx
            .query_row(&format!("{statement} RETURNING {FIELDS}"), fields, row)
            .optional()?;
        if edit && saved.is_some() {
            tx.execute(
                "DELETE FROM ssh_patch_reports WHERE server_id=?1 OR server_id IN (SELECT id FROM ssh_servers WHERE jump=?1)",
                [id],
            )?;
            tx.execute(
                "UPDATE ssh_servers SET last_test=NULL,tested_at=NULL WHERE jump=?1",
                [id],
            )?;
        }
        tx.commit()?;
        Ok(saved)
    }

    pub fn uses_bastion(&self, id: &str) -> Result<bool> {
        self.0.lock().unwrap().query_row(
            "SELECT EXISTS(SELECT 1 FROM ssh_servers WHERE jump=?1)",
            [id],
            |row| row.get(0),
        )
    }

    pub fn remove_server(&self, id: &str) -> Result<bool> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .execute("DELETE FROM ssh_servers WHERE id=?1", [id])?
            > 0)
    }

    pub fn record_server_test(&self, id: &str, state: &str) -> Result<Server> {
        self.0.lock().unwrap().query_row(
            &format!(
                "UPDATE ssh_servers SET last_test=?2,tested_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
                WHERE id=?1 RETURNING {FIELDS}"
            ),
            params![id, state],
            row,
        )
    }
    pub fn patch_report(&self, id: &str) -> Result<Option<PatchReport>> {
        self.0
            .lock()
            .unwrap()
            .query_row(
                "SELECT checked_at,demo,inventory FROM ssh_patch_reports WHERE server_id=?1",
                [id],
                patch_report_row,
            )
            .optional()
    }

    pub fn record_clone_result(
        &self,
        session: &str,
        prompt: &str,
        result: std::result::Result<&str, &str>,
    ) -> Result<String> {
        let run = uuid::Uuid::new_v4().to_string();
        let (state, answer, error) = match result {
            Ok(answer) => ("completed", answer, None),
            Err(error) => ("failed", "", Some(error)),
        };
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO runs(id,session,state,prompt,answer,error,model)
             VALUES(?1,?2,?3,?4,?5,?6,'ssh-git')",
            params![run, session, state, prompt, answer, error],
        )?;
        tx.execute(
            "INSERT INTO events(run,kind,text) VALUES(?1,?2,?3)",
            params![run, state, error.unwrap_or(answer)],
        )?;
        tx.commit()?;
        Ok(run)
    }

    pub fn chat_server_id(&self, session: &str) -> Result<Option<String>> {
        self.0
            .lock()
            .unwrap()
            .query_row(
                "SELECT server_id FROM chat_server_bindings WHERE session=?1",
                [session],
                |row| row.get(0),
            )
            .optional()
    }

    pub fn save_patch_report(
        &self,
        id: &str,
        inventory: PatchInventory,
        demo: bool,
        chat: Option<(&str, &str, ChatPatchTarget)>,
    ) -> Result<(PatchReport, Option<String>)> {
        let data = json_text(&inventory)?;
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        let report = tx.query_row(
            "INSERT INTO ssh_patch_reports(server_id,checked_at,demo,inventory)
             VALUES(?1,strftime('%Y-%m-%dT%H:%M:%fZ','now'),?2,?3)
             ON CONFLICT(server_id) DO UPDATE SET checked_at=excluded.checked_at,demo=excluded.demo,inventory=excluded.inventory
             RETURNING checked_at,demo,inventory",
            params![id,demo,data], patch_report_row,
        )?;
        let run = if let Some((session, prompt, target)) = chat {
            let run = uuid::Uuid::new_v4().to_string();
            let answer = report.chat_summary(&target);
            tx.execute(
                "INSERT INTO runs(id,session,state,prompt,answer,model)
                 VALUES(?1,?2,'completed',?3,?4,'ssh-patches')",
                params![run, session, prompt, answer],
            )?;
            tx.execute(
                "INSERT INTO events(run,kind,text) VALUES(?1,'completed',?2)",
                params![run, answer],
            )?;
            let snapshot = json_text(&ChatPatchReport {
                target,
                report: &report,
            })?;
            tx.execute(
                "INSERT INTO chat_patch_reports(run,snapshot) VALUES(?1,?2)",
                params![run, snapshot],
            )?;
            Some(run)
        } else {
            None
        };
        tx.commit()?;
        Ok((report, run))
    }
}

fn row(row: &Row<'_>) -> Result<Server> {
    Ok(Server {
        id: row.get(0)?,
        target: ServerInput {
            name: row.get(1)?,
            host: row.get(2)?,
            port: row.get(3)?,
            username: row.get(4)?,
            host_key: row.get(5)?,
            jump: row.get(6)?,
        },
        last_test: row.get(7)?,
        tested_at: row.get(8)?,
    })
}

fn patch_report_row(row: &Row<'_>) -> Result<PatchReport> {
    let inventory: String = row.get(2)?;
    Ok(PatchReport {
        checked_at: row.get(0)?,
        demo: row.get(1)?,
        inventory: serde_json::from_str(&inventory).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                2,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
    })
}

fn json_text(value: &impl serde::Serialize) -> Result<String> {
    serde_json::to_string(value)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
}
