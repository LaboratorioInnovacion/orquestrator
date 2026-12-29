use super::{
    ServerInput, TestInput, outcome_status, run_operation, start_operation, test_password,
};
use crate::{Api, App, Provider, bad, conflict, missing, unavailable};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    routing::get,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::Arc;

const SCRIPT: &[u8] = include_bytes!("../ubuntu_patches.py");

#[derive(Deserialize, Serialize)]
struct Patch {
    package: String,
    installed: String,
    security: String,
    candidate: String,
    origins: Vec<String>,
}

#[derive(Deserialize, Serialize)]
pub struct PatchInventory {
    ubuntu: String,
    oldest_index: i64,
    total: usize,
    packages: Vec<Patch>,
}

#[derive(Deserialize, Serialize)]
pub struct PatchReport {
    pub(crate) checked_at: String,
    pub(crate) demo: bool,
    pub(crate) inventory: PatchInventory,
}

#[derive(Deserialize, Serialize)]
pub struct ChatPatchTarget {
    name: String,
    host: String,
    port: u16,
    username: String,
    via: Option<String>,
    pub(super) revision: String,
}

impl ChatPatchTarget {
    pub(super) fn new(target: &ServerInput, relay: Option<&ServerInput>) -> Self {
        let encoded = serde_json::to_vec(&(target, relay)).expect("Configuración SSH serializable");
        let hash = Sha256::digest(encoded);
        Self {
            name: target.name.clone(),
            host: target.host.clone(),
            port: target.port,
            username: target.username.clone(),
            via: relay.map(|entry| entry.name.clone()),
            revision: hash.iter().map(|byte| format!("{byte:02x}")).collect(),
        }
    }
}

#[derive(Deserialize, Serialize)]
pub struct ChatPatchReport<T = PatchReport> {
    pub(crate) target: ChatPatchTarget,
    pub(crate) report: T,
}

impl PatchReport {
    pub(crate) fn chat_summary(&self, target: &ChatPatchTarget) -> String {
        let mut lines = vec![format!(
            "{}Consulta de seguridad para {}. Ubuntu {}. {} paquetes con actualización de seguridad disponibles.",
            if self.demo { "Simulación. " } else { "" },
            target.name,
            self.inventory.ubuntu,
            self.inventory.total,
        )];
        for patch in self.inventory.packages.iter().take(12) {
            lines.push(format!(
                "- {}: {} → {}",
                patch.package, patch.installed, patch.security
            ));
        }
        if self.inventory.total > 12 {
            lines.push("Lista resumida. El informe del chat contiene más detalles.".to_owned());
        }
        lines.join("\n")
    }
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route(
            "/servers/{id}/patches",
            get(latest).post(scan).layer(DefaultBodyLimit::max(8192)),
        )
        .route("/sessions/{id}/server", get(chat_target))
        .route(
            "/sessions/{id}/patches",
            axum::routing::post(chat_scan).layer(DefaultBodyLimit::max(8192)),
        )
}

#[derive(Serialize)]
struct ChatServerTarget {
    server_id: String,
    #[serde(flatten)]
    target: ChatPatchTarget,
}

async fn chat_target(
    State(app): State<Arc<App>>,
    Path(session): Path<String>,
) -> Api<Json<Option<ChatServerTarget>>> {
    if !app.db.exists(&session)? {
        return Err(missing());
    }
    let Some(id) = app.db.chat_server_id(&session)? else {
        return Ok(Json(None));
    };
    let target = app.db.server(&id)?.ok_or_else(missing)?.target;
    let relay = match &target.jump {
        Some(id) => Some(app.db.server(id)?.ok_or_else(missing)?.target),
        None => None,
    };
    Ok(Json(Some(ChatServerTarget {
        server_id: id,
        target: ChatPatchTarget::new(&target, relay.as_ref()),
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChatScan {
    revision: String,
    prompt: Option<String>,
    password: Option<String>,
}

async fn chat_scan(
    State(app): State<Arc<App>>,
    Path(session): Path<String>,
    Json(input): Json<ChatScan>,
) -> Api<Json<Value>> {
    let id = app
        .db
        .chat_server_id(&session)?
        .ok_or_else(|| bad("Este chat no está vinculado a un servidor."))?;
    let password = test_password(Some(Json(TestInput {
        password: input.password,
    })))?;
    let prompt = input.prompt.as_deref().unwrap_or("").trim();
    if prompt.len() > 500 {
        return Err(bad("El pedido de consulta puede tener hasta 500 bytes."));
    }
    let prompt = if prompt.is_empty() {
        "Buscar parches de seguridad"
    } else {
        prompt
    };
    let (target, relay, _running) = start_operation(&app, &id, password.is_some())?;
    let destination = ChatPatchTarget::new(&target, relay.as_ref());
    if input.revision != destination.revision {
        return Err(conflict(
            "El destino del chat cambió. Volvé a abrir la confirmación y revisá el servidor.",
        ));
    }
    let (report, run) = collect(&app, &target, relay.as_ref(), password.as_deref())
        .await
        .and_then(|(inventory, demo)| {
            app.db
                .save_patch_report(&id, inventory, demo, Some((&session, prompt, destination)))
                .map_err(Into::into)
        })?;
    Ok(Json(json!({"run":run,"checked_at":report.checked_at})))
}

async fn latest(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> Api<Json<Option<PatchReport>>> {
    if app.db.server(&id)?.is_none() {
        return Err(missing());
    }
    Ok(Json(app.db.patch_report(&id)?))
}

async fn scan(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    input: Option<Json<TestInput>>,
) -> Api<Json<PatchReport>> {
    let password = test_password(input)?;
    let (target, relay, _running) = start_operation(&app, &id, password.is_some())?;
    let (inventory, demo) = collect(&app, &target, relay.as_ref(), password.as_deref()).await?;
    Ok(Json(
        app.db.save_patch_report(&id, inventory, demo, None)?.0,
    ))
}

async fn collect(
    app: &App,
    target: &ServerInput,
    relay: Option<&ServerInput>,
    password: Option<&str>,
) -> Api<(PatchInventory, bool)> {
    let demo = matches!(app.provider, Provider::Demo);
    let inventory = if demo {
        PatchInventory {
            ubuntu: "noble".into(),
            oldest_index: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64,
            total: 1,
            packages: vec![Patch {
                package: "openssl".into(),
                installed: "3.0.13-0ubuntu3".into(),
                security: "3.0.13-0ubuntu3.9".into(),
                candidate: "3.0.13-0ubuntu3.9".into(),
                origins: vec!["noble-security".into()],
            }],
        }
    } else {
        let outcome = tokio::select! {
            _ = app.shutdown.cancelled() => return Err(unavailable("Se canceló la consulta de parches.")),
            outcome = run_operation(target, relay, password, Some(SCRIPT)) => outcome,
        };
        let output = match &outcome {
            Ok(output) if output.status.success() => output,
            Ok(output) if output.status.code() == Some(40) => {
                return Err(bad("La consulta de parches está disponible para Ubuntu."));
            }
            Ok(output) if matches!(output.status.code(), Some(41 | 127)) => {
                return Err(bad(
                    "El VPS necesita Python 3 y el paquete python3-apt para leer los índices.",
                ));
            }
            Ok(output) if output.status.code() == Some(42) => {
                return Err(bad(
                    "APT no tiene índices de seguridad de Ubuntu disponibles. Revisá la configuración y el refresco de APT en el VPS.",
                ));
            }
            _ => {
                return Err(unavailable(match outcome_status(&outcome) {
                    "authentication" => {
                        "El VPS rechazó la autenticación SSH. Revisá el usuario, la clave o la contraseña."
                    }
                    "host_key" => "No se pudo verificar la huella SSH del servidor o del bastión.",
                    "timeout" => "La consulta de parches agotó el tiempo de espera.",
                    "client_missing" => "Activá el cliente OpenSSH del sistema.",
                    "dns" => "No se pudo resolver el nombre DNS del servidor.",
                    "refused" | "unreachable" => {
                        "No se pudo llegar al puerto SSH del servidor. Revisá la dirección y la red."
                    }
                    _ => "No se pudo completar la consulta de APT por SSH.",
                }));
            }
        };
        parse_inventory(&output.stdout)?
    };
    Ok((inventory, demo))
}

fn safe_field(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && s.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b':' | b'.' | b'+' | b'-' | b'~')
        })
}

fn parse_inventory(stdout: &[u8]) -> Api<PatchInventory> {
    let invalid = || unavailable("El VPS devolvió un informe de parches incompleto o inválido.");
    let text = std::str::from_utf8(stdout).map_err(|_| invalid())?;
    let payload = text
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("ORQ_PATCHES_V1 "))
        .ok_or_else(invalid)?;
    let report: PatchInventory = serde_json::from_str(payload).map_err(|_| invalid())?;
    if !safe_field(&report.ubuntu, 64)
        || !(0..=253_402_300_799).contains(&report.oldest_index)
        || report.packages.len() != report.total.min(200)
        || report.packages.iter().any(|p| {
            !safe_field(&p.package, 200)
                || !safe_field(&p.installed, 256)
                || !safe_field(&p.security, 256)
                || !safe_field(&p.candidate, 256)
                || !(1..=3).contains(&p.origins.len())
                || p.origins.iter().any(|s| !safe_field(s, 96))
        })
    {
        return Err(invalid());
    }
    Ok(report)
}
