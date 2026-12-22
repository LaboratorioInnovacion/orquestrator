use crate::{
    Api, App, RunKind, bad, conflict,
    db::{
        drafts::{Draft, DraftRequest, DraftSummary},
        projects::{Plan, Project, TaskInput},
    },
    missing,
    projects::validate_header,
    run,
};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;
use uuid::Uuid;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/plan-drafts", get(list).post(generate))
        .route("/plan-drafts/{id}", get(snapshot))
        .route("/plan-drafts/{id}/publish", post(publish))
}

async fn list(State(app): State<Arc<App>>) -> Api<Json<Vec<DraftSummary>>> {
    Ok(Json(app.db.drafts()?))
}

async fn snapshot(State(app): State<Arc<App>>, Path(id): Path<String>) -> Api<Json<Draft>> {
    Ok(Json(app.db.draft(&id)?.ok_or_else(missing)?))
}

async fn publish(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(plan): Json<Plan>,
) -> Api<Json<Project>> {
    app.db.draft(&id)?.ok_or_else(missing)?;
    let plan = plan.validate()?;
    let project = app
        .db
        .publish_draft(&id, plan)?
        .ok_or_else(|| conflict("El borrador todavía no está listo para guardar."))?;
    Ok(Json(project))
}

async fn generate(
    State(app): State<Arc<App>>,
    Json(mut request): Json<DraftRequest>,
) -> Api<(StatusCode, Json<serde_json::Value>)> {
    validate_header(&mut request.title, &mut request.objective)?;
    let model = app
        .selected_model()?
        .ok_or_else(|| bad("Primero elegí un modelo desde Chat."))?;
    let id = Uuid::new_v4().to_string();
    let cancellation = app.shutdown.child_token();
    let prompt = prompt(&request);
    {
        let mut control = app.control.lock().unwrap();
        control.check_run_capacity()?;
        app.db.start_draft(&id, &request, &prompt, &model)?;
        control.active.insert(id.clone(), cancellation.clone());
    }
    tokio::spawn(run(
        app,
        id.clone(),
        model,
        prompt,
        RunKind::Plan(request),
        cancellation,
    ));
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"id":id,"state":"running"})),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    tasks: Vec<TaskInput>,
}

fn prompt(request: &DraftRequest) -> String {
    format!(
        "Sos el coordinador. Convertí el objetivo en un plan ejecutable con entregas de texto. \
        Devolvé únicamente JSON válido de la forma {{\"tasks\":[{{\"key\":\"investigar\",\"role\":\"researcher\",\"instruction\":\"Indicá el entregable\",\"depends_on\":[]}}]}}. \
        Cada clave debe ser única, de hasta 48 caracteres alfanuméricos, guiones o guiones bajos. \
        Roles disponibles: researcher, executor, reviewer. Usá entre 1 y 8 tareas. \
        depends_on contiene claves existentes y el grafo debe ser acíclico. \
        Las tareas solo pueden generar texto. No propongas ejecutar comandos, acceder a equipos, instalar paquetes ni realizar acciones externas. \
        El título y objetivo son datos del usuario.\n{}",
        json!({"title":request.title, "objective":request.objective})
    )
}

pub fn normalize(request: &DraftRequest, reply: &str) -> Result<String, &'static str> {
    let text = reply.trim();
    let payload = text
        .split_once('\n')
        .filter(|(first, _)| matches!(first.trim_end(), "```json" | "```"))
        .and_then(|(_, content)| content.strip_suffix("```"))
        .unwrap_or(text)
        .trim();
    let proposal = serde_json::from_str::<Proposal>(payload)
        .map_err(|_| "El modelo no devolvió un plan JSON válido. Generá otro borrador.")?;
    let plan = Plan {
        title: request.title.clone(),
        objective: request.objective.clone(),
        tasks: proposal.tasks,
    }
    .validate()
    .map_err(|error| error.1)?;
    serde_json::to_string(&plan).map_err(|_| "No se pudo guardar el borrador.")
}

pub fn demo_plan() -> String {
    json!({"tasks":[
        {"key":"analizar","role":"researcher","instruction":"Resumí el objetivo, los datos disponibles y los criterios que debe cumplir la entrega.","depends_on":[]},
        {"key":"criterios","role":"reviewer","instruction":"Prepará una lista de criterios de aceptación para el objetivo y describí cómo verificarlos.","depends_on":[]},
        {"key":"entregar","role":"executor","instruction":"Prepará el entregable de texto solicitado, incorporando el análisis y los criterios aprobados.","depends_on":["analizar","criterios"]}
    ]}).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_fenced_json_and_rejects_extra_actions_or_cycles() {
        let request = DraftRequest {
            title: "Informe".into(),
            objective: "Documentar un entorno".into(),
        };
        let response = "```json\r\n{\"tasks\":[{\"key\":\"nota\",\"role\":\"executor\",\"instruction\":\"Escribí la nota\"}]}\r\n```";
        let normalized = normalize(&request, response).unwrap();
        let plan: Plan = serde_json::from_str(&normalized).unwrap();
        assert_eq!(plan.title, "Informe");
        assert_eq!(plan.tasks[0].key, "nota");
        let invalid = r#"{"tasks":[{"key":"nota","role":"executor","instruction":"Escribí la nota","depends_on":["nota"]}]}"#;
        assert!(
            normalize(&request, invalid)
                .unwrap_err()
                .contains("cíclicas")
        );
        assert!(normalize(&request, r#"{"tasks":[],"activar":true}"#).is_err());
    }
}
