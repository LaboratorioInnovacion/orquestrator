use crate::{
    Api, App, Provider, RunKind, bad, conflict,
    db::projects::{Decision, Plan, Project, Snapshot},
    missing, run,
};
use axum::{
    Json, Router,
    extract::{Path, State},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashSet, sync::Arc, time::Duration};
use tokio::time;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/projects", get(list).post(create))
        .route("/projects/{id}", get(snapshot))
        .route("/projects/{id}/active", post(activate))
        .route("/projects/{id}/tasks/{key}/review", post(review))
}

impl Plan {
    fn validate(mut self) -> Api<Self> {
        self.title = self.title.trim().to_owned();
        self.objective = self.objective.trim().to_owned();
        if self.title.is_empty()
            || self.title.chars().count() > 120
            || self.objective.is_empty()
            || self.objective.len() > 6000
        {
            return Err(bad("Indicá un nombre y un objetivo de hasta 6.000 bytes."));
        }
        if !(1..=20).contains(&self.tasks.len()) {
            return Err(bad("El plan debe tener entre una y veinte tareas."));
        }
        for task in &mut self.tasks {
            task.instruction = task.instruction.trim().to_owned();
            if task.key.is_empty()
                || task.key.len() > 48
                || !task
                    .key
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                || task.instruction.is_empty()
                || task.instruction.len() > 4000
            {
                return Err(bad(
                    "Cada tarea necesita una clave sin espacios y una instrucción de hasta 4.000 bytes.",
                ));
            }
        }
        let keys: HashSet<&str> = self.tasks.iter().map(|task| task.key.as_str()).collect();
        if keys.len() != self.tasks.len() {
            return Err(bad("Las claves de las tareas deben ser únicas."));
        }
        for task in &self.tasks {
            let unique: HashSet<_> = task.depends_on.iter().collect();
            if unique.len() != task.depends_on.len()
                || !unique.iter().all(|key| keys.contains(key.as_str()))
            {
                return Err(bad("Una dependencia es desconocida o está repetida."));
            }
        }
        let mut visited = HashSet::new();
        while visited.len() < keys.len() {
            let before = visited.len();
            for task in &self.tasks {
                if task
                    .depends_on
                    .iter()
                    .all(|dep| visited.contains(dep.as_str()))
                {
                    visited.insert(task.key.as_str());
                }
            }
            if visited.len() == before {
                return Err(bad("El plan tiene dependencias cíclicas."));
            }
        }
        Ok(self)
    }
}

async fn create(State(app): State<Arc<App>>, Json(plan): Json<Plan>) -> Api<Json<Project>> {
    Ok(Json(app.db.create_project(plan.validate()?)?))
}

async fn list(State(app): State<Arc<App>>) -> Api<Json<Vec<Project>>> {
    Ok(Json(app.db.projects()?))
}

async fn snapshot(State(app): State<Arc<App>>, Path(id): Path<String>) -> Api<Json<Snapshot>> {
    Ok(Json(app.db.snapshot(&id)?.ok_or_else(missing)?))
}

#[derive(Deserialize)]
struct Activation {
    active: bool,
}

async fn activate(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(body): Json<Activation>,
) -> Api<Json<Value>> {
    if body.active && matches!(app.provider, Provider::Codex(_)) && app.db.model()?.is_none() {
        return Err(conflict(
            "Elegí un modelo desde Chat antes de activar el plan.",
        ));
    }
    if !app.db.set_project_active(&id, body.active)? {
        return Err(missing());
    }
    Ok(Json(json!({"active":body.active})))
}

#[derive(Deserialize)]
struct Review {
    run: String,
    decision: Decision,
    #[serde(default)]
    note: String,
}

async fn review(
    State(app): State<Arc<App>>,
    Path((id, key)): Path<(String, String)>,
    Json(body): Json<Review>,
) -> Api<Json<Value>> {
    let note = body.note.trim();
    if note.len() > 2000 || (matches!(body.decision, Decision::Revise) && note.is_empty()) {
        return Err(bad("Escribí una corrección de hasta 2.000 bytes."));
    }
    if !app
        .db
        .review_task(&id, &key, &body.run, body.decision, note)?
    {
        return Err(conflict(
            "El intento cambió, ya fue revisado o alcanzó el límite de reintentos.",
        ));
    }
    Ok(Json(json!({"updated":true})))
}

pub async fn schedule(app: Arc<App>) {
    let mut interval = time::interval(Duration::from_millis(200));
    interval.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = app.shutdown.cancelled() => break,
            _ = interval.tick() => {
                if let Err(error) = dispatch(&app) {
                    eprintln!("No se pudo iniciar una tarea del plan: {error}");
                    time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
    }
}

fn dispatch(app: &Arc<App>) -> rusqlite::Result<()> {
    let model = match app.provider {
        Provider::Demo => "demo".to_owned(),
        Provider::Codex(_) => {
            let Some(model) = app.db.model()? else {
                return Ok(());
            };
            model
        }
    };
    let mut control = app.control.lock().unwrap();
    while control.active.len() < 4 && !control.link.pending() && !app.shutdown.is_cancelled() {
        let Some(claim) = app.db.claim_task(&model)? else {
            break;
        };
        let cancellation = app.shutdown.child_token();
        control
            .active
            .insert(claim.id.clone(), cancellation.clone());
        tokio::spawn(run(
            app.clone(),
            claim.id,
            model.clone(),
            claim.prompt,
            RunKind::Task(claim.key),
            cancellation,
        ));
    }
    Ok(())
}
