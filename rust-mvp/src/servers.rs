use crate::{Api, App, Provider, bad, conflict, missing, unavailable};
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
    process::{ExitStatus, Stdio},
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
        validate_address(&self.host, self.port)?;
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

fn validate_address(host: &str, port: u16) -> Api<()> {
    if port == 0 || !valid_host(host) {
        return Err(bad("Indicá un nombre DNS o una IP y un puerto SSH válido."));
    }
    Ok(())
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
        .route("/servers/discover-key", post(discover_key))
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Discovery {
    host: String,
    port: u16,
    jump: Option<String>,
}

#[derive(Serialize)]
struct HostKey {
    key: String,
    fingerprint: String,
    demo: bool,
}

async fn discover_key(
    State(app): State<Arc<App>>,
    Json(input): Json<Discovery>,
) -> Api<Json<HostKey>> {
    let host = input.host.trim().to_ascii_lowercase();
    validate_address(&host, input.port)?;
    let (relay, _running) = {
        let mut busy = app.server_tests.0.lock().unwrap();
        let id = format!(
            "discovery/{host}/{}/{}",
            input.port,
            input.jump.as_deref().unwrap_or("")
        );
        if busy.len() >= 4 || busy.contains(&id) {
            return Err(conflict(
                "Ya hay una detección de este destino o cuatro comprobaciones SSH en curso.",
            ));
        }
        let relay = if let Some(jump) = &input.jump {
            let relay = app.db.server(jump)?.ok_or_else(missing)?.target;
            if relay.jump.is_some() {
                return Err(bad("Elegí un bastión conectado directamente."));
            }
            Some(relay)
        } else {
            None
        };
        busy.insert(id.clone());
        (
            relay,
            ActiveTest {
                tests: &app.server_tests,
                id,
            },
        )
    };
    let target = ServerInput {
        name: String::new(),
        host,
        port: input.port,
        username: "orq-discovery".to_owned(),
        host_key: String::new(),
        jump: input.jump,
    };
    if matches!(app.provider, Provider::Demo) {
        return Ok(Json(HostKey {
            key: DEMO_PUBLIC_KEY.to_owned(),
            fingerprint: DEMO_FINGERPRINT.to_owned(),
            demo: true,
        }));
    }
    let result = tokio::select! {
        _ = app.shutdown.cancelled() => Err(unavailable("La detección se canceló.")),
        result = read_host_key(&target, relay.as_ref()) => result,
    };
    result.map(Json)
}

fn ssh_program(binary: &str) -> PathBuf {
    if cfg!(windows) {
        return std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
            .join(r"System32\OpenSSH")
            .join(format!("{binary}.exe"));
    }
    PathBuf::from(binary)
}

fn host_config(config: &mut String, alias: &str, target: &ServerInput) {
    writeln!(
        config,
        "Host {alias}\n  HostName {}\n  User {}\n  Port {}\n  HostKeyAlias {alias}",
        target.host, target.username, target.port
    )
    .expect("escritura en memoria");
}

fn ssh_config(
    target: &ServerInput,
    relay: Option<&ServerInput>,
    discover: bool,
) -> io::Result<tempfile::TempDir> {
    let dir = tempfile::Builder::new()
        .prefix("orquestrator-ssh-")
        .tempdir()?;
    let mut config = String::new();
    let mut keys = String::new();
    host_config(&mut config, "orq-target", target);
    if discover {
        config.push_str(concat!(
            "  StrictHostKeyChecking accept-new\n",
            "  UserKnownHostsFile candidate_hosts\n",
            "  HashKnownHosts no\n",
            "  PreferredAuthentications none\n",
            "  PubkeyAuthentication no\n",
            "  IdentityAgent none\n",
        ));
    } else {
        writeln!(keys, "orq-target {}", target.host_key).expect("escritura en memoria");
    }
    if let Some(relay) = relay {
        config.push_str("  ProxyJump orq-relay\n");
        host_config(&mut config, "orq-relay", relay);
        writeln!(keys, "orq-relay {}", relay.host_key).expect("escritura en memoria");
    }
    config.push_str(concat!(
        "Host *\n",
        "  BatchMode yes\n",
        "  StrictHostKeyChecking yes\n",
        "  CheckHostIP no\n",
        "  UserKnownHostsFile known_hosts\n",
        "  GlobalKnownHostsFile none\n",
        "  UpdateHostKeys no\n",
        "  ForwardAgent no\n",
        "  ForwardX11 no\n",
        "  PasswordAuthentication no\n",
        "  KbdInteractiveAuthentication no\n",
        "  ConnectTimeout 6\n",
        "  ConnectionAttempts 1\n",
        "  LogLevel ERROR\n",
    ));
    fs::write(dir.path().join("ssh_config"), config)?;
    fs::write(dir.path().join("known_hosts"), keys)?;
    Ok(dir)
}

enum SshFailure {
    ClientMissing,
    Timeout,
    Local,
}

async fn exchange(dir: &tempfile::TempDir, args: &[&str]) -> Result<ExitStatus, SshFailure> {
    let mut ssh = Command::new(ssh_program("ssh"));
    ssh.current_dir(dir.path())
        .args(["-F", "ssh_config"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut process = ssh.spawn().map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            SshFailure::ClientMissing
        } else {
            SshFailure::Local
        }
    })?;
    match time::timeout(Duration::from_secs(18), process.wait()).await {
        Ok(result) => result.map_err(|_| SshFailure::Local),
        Err(_) => {
            let _ = process.kill().await;
            Err(SshFailure::Timeout)
        }
    }
}

async fn probe(target: &ServerInput, relay: Option<&ServerInput>) -> &'static str {
    let Ok(dir) = ssh_config(target, relay, false) else {
        return "local_error";
    };
    match exchange(&dir, &["-nT", "orq-target", "true"]).await {
        Ok(result) if result.success() => "ok",
        Ok(_) => "failed",
        Err(SshFailure::ClientMissing) => "client_missing",
        Err(SshFailure::Timeout) => "timeout",
        Err(SshFailure::Local) => "local_error",
    }
}

async fn read_host_key(target: &ServerInput, relay: Option<&ServerInput>) -> Api<HostKey> {
    let local = || unavailable("No se pudo preparar la detección de la clave SSH.");
    let dir = ssh_config(target, relay, true).map_err(|_| local())?;
    // OpenSSH records the candidate during key exchange. The destination receives
    // no user credentials or command, and the bastion only uses its pinned key.
    let attempt = exchange(&dir, &["-nNT", "orq-target"]).await;
    if matches!(attempt, Err(SshFailure::ClientMissing)) {
        return Err(unavailable(
            "Activá el cliente OpenSSH del sistema para detectar la clave.",
        ));
    }
    let raw = fs::read_to_string(dir.path().join("candidate_hosts")).map_err(|_| {
        unavailable("No se recibió la clave. Revisá la dirección, el puerto y el bastión.")
    })?;
    let mut fields = raw.split_whitespace();
    if fields.next() != Some("orq-target") {
        return Err(local());
    }
    let (Some(algorithm), Some(blob)) = (fields.next(), fields.next()) else {
        return Err(local());
    };
    let mut keygen = Command::new(ssh_program("ssh-keygen"));
    keygen
        .current_dir(dir.path())
        .args(["-l", "-E", "sha256", "-f", "candidate_hosts"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let output = time::timeout(Duration::from_secs(3), keygen.output())
        .await
        .map_err(|_| local())?
        .map_err(|_| local())?;
    let text = String::from_utf8_lossy(&output.stdout);
    let fingerprint = text
        .split_whitespace()
        .nth(1)
        .filter(|value| output.status.success() && value.starts_with("SHA256:"))
        .ok_or_else(local)?;
    Ok(HostKey {
        key: format!("{algorithm} {blob}"),
        fingerprint: fingerprint.to_owned(),
        demo: false,
    })
}

const DEMO_PUBLIC_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAID2HjhQK/gh3PJMEZ90y79n6zaLPsoqF3ftPYMwlr4mh";
const DEMO_FINGERPRINT: &str = "SHA256:c715UMfplO+sNyPF2I/suG1wAiYfCf3UvU7hnN0QpSQ";
