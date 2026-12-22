use crate::{Api, App, Provider, bad, conflict, missing};
use axum::{
    Json, Router,
    extract::{Path, State},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fmt::Write,
    fs, io,
    net::IpAddr,
    path::PathBuf,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{process::Command, time};
use uuid::Uuid;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ServerInput {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub host_key: String,
    pub jump: Option<String>,
}

#[derive(Serialize)]
pub struct Server {
    pub id: String,
    #[serde(flatten)]
    pub target: ServerInput,
    pub last_test: Option<String>,
    pub tested_at: Option<String>,
}

#[derive(Default)]
pub struct ServerTests(Mutex<HashSet<String>>);

struct ActiveTest<'a> {
    tests: &'a ServerTests,
    id: String,
}

impl Drop for ActiveTest<'_> {
    fn drop(&mut self) {
        self.tests.0.lock().unwrap().remove(&self.id);
    }
}

impl ServerInput {
    fn validate(&mut self) -> Api<()> {
        self.name = self.name.trim().to_owned();
        self.host = self.host.trim().to_owned();
        self.username = self.username.trim().to_owned();
        if self.name.is_empty()
            || self.name.chars().count() > 100
            || self.name.chars().any(char::is_control)
        {
            return Err(bad(
                "Escribí un nombre para el servidor de hasta 100 caracteres.",
            ));
        }
        if !valid_host(&self.host) || self.port == 0 {
            return Err(bad("Indicá un nombre DNS o una IP y un puerto SSH válido."));
        }
        if self.username.is_empty()
            || self.username.len() > 64
            || self.username.starts_with('-')
            || !self
                .username
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(bad("Indicá un usuario SSH válido."));
        }
        let mut fields = self.host_key.split_whitespace();
        let algorithm = fields.next().unwrap_or_default();
        let key = fields.next().unwrap_or_default();
        if self.host_key.contains(['\r', '\n'])
            || !matches!(
                algorithm,
                "ssh-ed25519"
                    | "ecdsa-sha2-nistp256"
                    | "ecdsa-sha2-nistp384"
                    | "ecdsa-sha2-nistp521"
                    | "ssh-rsa"
            )
            || !(32..=4096).contains(&key.len())
            || !key
                .trim_end_matches('=')
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
        {
            return Err(bad(
                "Pegá la clave pública de host SSH en una línea, con su tipo y valor.",
            ));
        }
        self.host_key = format!("{algorithm} {key}");
        Ok(())
    }
}

fn valid_host(host: &str) -> bool {
    host.parse::<IpAddr>().is_ok()
        || (host.len() <= 253
            && host
                .strip_suffix('.')
                .unwrap_or(host)
                .split('.')
                .all(|label| {
                    !label.is_empty()
                        && label.len() <= 63
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                }))
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/servers", get(list).post(create))
        .route("/servers/{id}", post(edit).delete(remove))
        .route("/servers/{id}/test", post(test))
}

async fn list(State(app): State<Arc<App>>) -> Api<Json<Vec<Server>>> {
    Ok(Json(app.db.servers()?))
}

async fn create(State(app): State<Arc<App>>, Json(input): Json<ServerInput>) -> Api<Json<Server>> {
    save(&app, Uuid::new_v4().to_string(), input, false)
}

async fn edit(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(input): Json<ServerInput>,
) -> Api<Json<Server>> {
    save(&app, id, input, true)
}

fn save(app: &App, id: String, mut input: ServerInput, edit: bool) -> Api<Json<Server>> {
    input.validate()?;
    let busy = app.server_tests.0.lock().unwrap();
    if !busy.is_empty() {
        return Err(conflict(
            "Esperá a que terminen las pruebas SSH para editar el inventario.",
        ));
    }
    if let Some(jump) = &input.jump {
        if jump == &id || app.db.uses_bastion(&id)? {
            return Err(bad(
                "Un bastión debe tener una conexión directa y distinta del servidor.",
            ));
        }
        let relay = app.db.server(jump)?.ok_or_else(missing)?;
        if relay.target.jump.is_some() {
            return Err(bad("Elegí un bastión conectado directamente."));
        }
    }
    Ok(Json(
        app.db.save_server(&id, input, edit)?.ok_or_else(missing)?,
    ))
}

async fn remove(State(app): State<Arc<App>>, Path(id): Path<String>) -> Api<Json<Value>> {
    let busy = app.server_tests.0.lock().unwrap();
    if !busy.is_empty() || app.db.uses_bastion(&id)? {
        return Err(conflict(
            "Terminá las pruebas SSH y desvinculá los servidores que usan este bastión.",
        ));
    }
    if !app.db.remove_server(&id)? {
        return Err(missing());
    }
    Ok(Json(json!({"removed":true})))
}

async fn test(State(app): State<Arc<App>>, Path(id): Path<String>) -> Api<Json<Server>> {
    let (target, relay, _running) = {
        let mut busy = app.server_tests.0.lock().unwrap();
        if busy.len() >= 4 || busy.contains(&id) {
            return Err(conflict(
                "Ya hay una prueba de este servidor o cuatro pruebas en curso.",
            ));
        }
        let target = app.db.server(&id)?.ok_or_else(missing)?.target;
        let relay = match target.jump.as_deref() {
            Some(jump) => Some(app.db.server(jump)?.ok_or_else(missing)?.target),
            None => None,
        };
        busy.insert(id.clone());
        (
            target,
            relay,
            ActiveTest {
                tests: &app.server_tests,
                id: id.clone(),
            },
        )
    };
    let result = if matches!(app.provider, Provider::Demo) {
        "demo"
    } else {
        tokio::select! {
            _ = app.shutdown.cancelled() => "cancelled",
            state = probe(&target, relay.as_ref()) => state,
        }
    };
    Ok(Json(app.db.record_server_test(&id, result)?))
}

fn ssh_program() -> PathBuf {
    if cfg!(windows) {
        return std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
            .join(r"System32\OpenSSH\ssh.exe");
    }
    PathBuf::from("ssh")
}

fn host_config(config: &mut String, keys: &mut String, alias: &str, target: &ServerInput) {
    writeln!(
        config,
        "Host {alias}\n  HostName {}\n  User {}\n  Port {}\n  HostKeyAlias {alias}",
        target.host, target.username, target.port
    )
    .expect("escritura en memoria");
    writeln!(keys, "{alias} {}", target.host_key).expect("escritura en memoria");
}

async fn probe(target: &ServerInput, relay: Option<&ServerInput>) -> &'static str {
    let result = async {
        let dir = tempfile::Builder::new().prefix("orquestrator-ssh-").tempdir()?;
        let mut config = String::new();
        let mut keys = String::new();
        host_config(&mut config, &mut keys, "orq-target", target);
        if let Some(relay) = relay {
            config.push_str("  ProxyJump orq-relay\n");
            host_config(&mut config, &mut keys, "orq-relay", relay);
        }
        config.push_str("Host *\n  BatchMode yes\n  StrictHostKeyChecking yes\n  UserKnownHostsFile known_hosts\n  GlobalKnownHostsFile none\n  UpdateHostKeys no\n  ForwardAgent no\n  ForwardX11 no\n  PasswordAuthentication no\n  KbdInteractiveAuthentication no\n  ConnectTimeout 6\n  ConnectionAttempts 1\n  LogLevel ERROR\n");
        fs::write(dir.path().join("ssh_config"), config)?;
        fs::write(dir.path().join("known_hosts"), keys)?;
        let mut ssh = Command::new(ssh_program());
        ssh.current_dir(dir.path())
            .args(["-F", "ssh_config", "-nT", "orq-target", "true"])
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .kill_on_drop(true);
        let mut process = match ssh.spawn() {
            Ok(child) => child,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok("client_missing"),
            Err(error) => return Err(error),
        };
        match time::timeout(Duration::from_secs(18), process.wait()).await {
            Ok(result) => Ok(if result?.success() { "ok" } else { "failed" }),
            Err(_) => {
                let _ = process.kill().await;
                Ok("timeout")
            }
        }
    }.await;
    result.unwrap_or("local_error")
}
