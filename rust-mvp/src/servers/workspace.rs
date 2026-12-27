use super::{
    ChatPatchTarget, TestInput, outcome_status, run_operation, start_operation, test_password,
};
use crate::{Api, App, Provider, bad, conflict, unavailable};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    routing::post,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

const FILE_LIMIT: usize = 64 * 1024;
const HELPER: &[u8] = include_bytes!("workspace.py");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    revision: String,
    password: Option<String>,
    directory: String,
    path: String,
    operation: Operation,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Operation {
    List,
    Open,
    Save { revision: String, text: String },
    Diff { staged: bool },
}

#[derive(Serialize)]
struct RemoteRequest<'a> {
    directory: &'a str,
    path: &'a str,
    operation: &'a Operation,
}

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new().route(
        "/sessions/{id}/workspace",
        post(workspace).layer(DefaultBodyLimit::max(FILE_LIMIT * 6 + 16 * 1024)),
    )
}

async fn workspace(
    State(app): State<Arc<App>>,
    Path(session): Path<String>,
    Json(input): Json<Request>,
) -> Api<Json<Value>> {
    if matches!(app.provider, Provider::Demo) {
        return Err(bad(
            "Abrí Orquestrator en modo normal para editar un proyecto por SSH.",
        ));
    }
    if !input.directory.starts_with('/')
        || input.directory.len() > 4096
        || input.path.len() > 4096
        || input
            .directory
            .chars()
            .chain(input.path.chars())
            .any(char::is_control)
        || (!matches!(input.operation, Operation::List) && input.path.is_empty())
    {
        return Err(bad(
            "Ingresá una carpeta absoluta y una ruta válida del proyecto.",
        ));
    }
    if let Operation::Save { revision, text } = &input.operation
        && (text.len() > FILE_LIMIT
            || revision.len() != 64
            || !revision.bytes().all(|byte| byte.is_ascii_hexdigit()))
    {
        return Err(bad(
            "Usá la revisión del archivo abierto y un texto de hasta 64 KiB.",
        ));
    }
    let id = app
        .db
        .chat_server_id(&session)?
        .ok_or_else(|| bad("Este chat no está vinculado a un servidor."))?;
    let password = test_password(Some(Json(TestInput {
        password: input.password,
    })))?;
    let (target, relay, _running) = start_operation(&app, &id, password.is_some())?;
    if ChatPatchTarget::new(&target, relay.as_ref()).revision != input.revision {
        return Err(conflict(
            "El destino SSH cambió. Volvé a abrir el proyecto desde el chat.",
        ));
    }
    let payload = serde_json::to_vec(&RemoteRequest {
        directory: &input.directory,
        path: &input.path,
        operation: &input.operation,
    })
    .map_err(|_| unavailable("No se pudo preparar el pedido del editor SSH."))?;
    // El comando de OpenSSH es fijo. Los datos viajan como JSON codificado en el stdin de Python.
    let mut script = format!("ORQ_REQUEST = '{}'\n", STANDARD.encode(payload)).into_bytes();
    script.extend_from_slice(HELPER);
    let output = tokio::select! {
        _ = app.shutdown.cancelled() => return Err(unavailable("El motor se está cerrando.")),
        attempt = run_operation(&target, relay.as_ref(), password.as_deref(), Some(&script)) => attempt,
    };
    let state = outcome_status(&output);
    let Ok(output) = output else {
        return Err(unavailable(match state {
            "client_missing" => "Activá el cliente OpenSSH del sistema.",
            "timeout" => {
                "La operación SSH agotó el tiempo de espera. Si estabas guardando, recargá el archivo para comprobar su estado."
            }
            _ => "No se pudo completar la operación del editor SSH.",
        }));
    };
    if !output.status.success() {
        return Err(unavailable(match state {
            "authentication" => "El VPS rechazó la autenticación SSH.",
            "host_key" => "No se pudo verificar la huella SSH del servidor o del bastión.",
            "remote_command" if output.status.code() == Some(127) => {
                "El VPS necesita Python 3 en /usr/bin/python3."
            }
            _ => "No se pudo completar la operación del editor SSH.",
        }));
    }
    let line = std::str::from_utf8(&output.stdout)
        .ok()
        .and_then(|out| {
            out.lines()
                .rev()
                .find_map(|line| line.strip_prefix("ORQ_WORKSPACE_V1 "))
        })
        .ok_or_else(|| unavailable("El VPS devolvió una respuesta inválida del editor."))?;
    let result: Value = serde_json::from_str(line)
        .map_err(|_| unavailable("El VPS devolvió una respuesta inválida del editor."))?;
    if let Some(data) = result.get("data") {
        return Ok(Json(data.clone()));
    }
    Err(match result["error"].as_str() {
        Some("changed") => conflict(
            "El archivo cambió en el VPS. Copiá tu borrador o recargá la versión del servidor.",
        ),
        Some("path") => bad("Elegí una ruta del proyecto sin enlaces ni componentes reservados."),
        Some("file") => bad("El editor SSH admite archivos regulares UTF-8 de hasta 64 KiB."),
        Some("permission") => {
            bad("No se pudo acceder o guardar. Revisá la ruta y los permisos del VPS.")
        }
        Some("git") => bad("Git no pudo consultar ese archivo del repositorio remoto."),
        _ => unavailable("El VPS devolvió una respuesta inválida del editor."),
    })
}
