use super::{TestInput, outcome_status, run_operation, start_operation, test_password};
use crate::{Api, App, Provider, bad, missing, unavailable};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    routing::get,
};
use serde::{Deserialize, Serialize};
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

pub fn routes() -> Router<Arc<App>> {
    Router::new().route(
        "/servers/{id}/patches",
        get(latest).post(scan).layer(DefaultBodyLimit::max(8192)),
    )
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
            outcome = run_operation(&target, relay.as_ref(), password.as_deref(), Some(SCRIPT)) => outcome,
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
    Ok(Json(app.db.save_patch_report(&id, inventory, demo)?))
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
