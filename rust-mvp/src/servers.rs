use crate::{Api, App, Provider, bad, conflict, missing, unavailable};

mod clone_repo;
mod patches;
pub(crate) mod workspace;
pub use workspace::WorkspaceProposals;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    routing::{get, post},
};
pub use patches::{ChatPatchReport, ChatPatchTarget, PatchInventory, PatchReport};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fmt::Write,
    fs, io,
    io::{Read, Write as IoWrite},
    net::IpAddr,
    path::PathBuf,
    process::{ExitStatus, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    process::Command,
    time,
};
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
    patches::routes()
        .merge(clone_repo::routes())
        .merge(workspace::routes())
        .route("/servers", get(list).post(create))
        .route("/servers/discover-key", post(discover_key))
        .route("/servers/{id}", post(edit).delete(remove))
        .route(
            "/servers/{id}/test",
            post(test).layer(DefaultBodyLimit::max(8192)),
        )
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TestInput {
    password: Option<String>,
}

fn test_password(input: Option<Json<TestInput>>) -> Api<Option<String>> {
    let password = input.and_then(|Json(input)| input.password);
    if password.as_deref().is_some_and(|password| {
        password.is_empty() || password.len() > 1022 || password.contains(['\r', '\n', '\0'])
    }) {
        return Err(bad(
            "Ingresá una contraseña SSH de hasta 1022 bytes, en una sola línea.",
        ));
    }
    Ok(password)
}

fn start_operation<'a>(
    app: &'a App,
    id: &str,
    use_password: bool,
) -> Api<(ServerInput, Option<ServerInput>, ActiveTest<'a>)> {
    let mut busy = app.server_tests.0.lock().unwrap();
    if busy.len() >= 4 || busy.contains(id) {
        return Err(conflict(
            "Ya hay una prueba de este servidor o cuatro pruebas en curso.",
        ));
    }
    let target = app.db.server(id)?.ok_or_else(missing)?.target;
    let relay = match target.jump.as_deref() {
        Some(jump) => Some(app.db.server(jump)?.ok_or_else(missing)?.target),
        None => None,
    };
    if use_password && relay.is_some() {
        return Err(bad(
            "La prueba con contraseña está disponible para conexiones directas. Para usar un bastión, autenticá con una clave SSH.",
        ));
    }
    busy.insert(id.to_owned());
    Ok((
        target,
        relay,
        ActiveTest {
            tests: &app.server_tests,
            id: id.to_owned(),
        },
    ))
}

async fn test(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    input: Option<Json<TestInput>>,
) -> Api<Json<Server>> {
    let password = test_password(input)?;
    let (target, relay, _running) = start_operation(&app, &id, password.is_some())?;
    let result = if matches!(app.provider, Provider::Demo) {
        "demo"
    } else {
        tokio::select! {
            _ = app.shutdown.cancelled() => "cancelled",
            state = probe(&target, relay.as_ref(), password.as_deref()) => state,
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
    let mut directory = tempfile::Builder::new();
    directory.prefix("orquestrator-ssh-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        directory.permissions(fs::Permissions::from_mode(0o700));
    }
    let dir = directory.tempdir()?;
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

const ASKPASS_CHANNEL: &str = "ORQUESTOR_SSH_ASKPASS_CHANNEL";
const ASKPASS_TOKEN: &str = "ORQUESTOR_SSH_ASKPASS_TOKEN";

// OpenSSH launches this same executable as its password prompt helper.
// The environment carries a one-use capability. The secret travels over loopback.
pub fn askpass() -> Option<io::Result<()>> {
    let address = std::env::var(ASKPASS_CHANNEL).ok()?;
    Some((|| {
        let port: u16 = address.parse().map_err(io::Error::other)?;
        let token = std::env::var(ASKPASS_TOKEN).map_err(io::Error::other)?;
        let limit = Some(Duration::from_secs(3));
        let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        let mut stream = std::net::TcpStream::connect_timeout(&address, Duration::from_secs(3))?;
        stream.set_read_timeout(limit)?;
        stream.set_write_timeout(limit)?;
        stream.write_all(token.as_bytes())?;
        let mut secret = Vec::new();
        stream.take(1023).read_to_end(&mut secret)?;
        if secret.last() != Some(&b'\n') {
            return Err(io::Error::other("Canal SSH incompleto"));
        }
        io::stdout().lock().write_all(&secret)
    })())
}

struct PasswordPrompt {
    listener: TcpListener,
    token: String,
}

impl PasswordPrompt {
    async fn new() -> io::Result<Self> {
        Ok(Self {
            listener: TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?,
            token: crate::random_token(),
        })
    }

    fn args() -> [&'static str; 10] {
        [
            "-o",
            "BatchMode=no",
            "-o",
            "PasswordAuthentication=yes",
            "-o",
            "PreferredAuthentications=password",
            "-o",
            "PubkeyAuthentication=no",
            "-o",
            "NumberOfPasswordPrompts=1",
        ]
    }

    fn env(&self) -> io::Result<[(&'static str, std::ffi::OsString); 4]> {
        Ok([
            ("SSH_ASKPASS", std::env::current_exe()?.into_os_string()),
            ("SSH_ASKPASS_REQUIRE", "force".into()),
            (
                ASKPASS_CHANNEL,
                self.listener.local_addr()?.port().to_string().into(),
            ),
            (ASKPASS_TOKEN, self.token.clone().into()),
        ])
    }

    fn configure(&self, ssh: &mut Command) -> io::Result<()> {
        ssh.args(Self::args()).envs(self.env()?);
        Ok(())
    }

    async fn reply(&self, password: &str) -> io::Result<()> {
        let (mut stream, _) = self.listener.accept().await?;
        let mut token = vec![0; self.token.len()];
        time::timeout(Duration::from_secs(3), stream.read_exact(&mut token)).await??;
        if !bool::from(token.ct_eq(self.token.as_bytes())) {
            return Err(io::Error::other("Canal SSH no autorizado"));
        }
        stream.write_all(password.as_bytes()).await?;
        stream.write_all(b"\n").await?;
        stream.shutdown().await
    }
}

struct SshOutput {
    status: ExitStatus,
    diagnostics: Vec<u8>,
    stdout: Vec<u8>,
}

async fn exchange(
    dir: &tempfile::TempDir,
    args: &[&str],
    prompt: Option<&PasswordPrompt>,
    script: Option<&[u8]>,
) -> Result<SshOutput, SshFailure> {
    let mut ssh = Command::new(ssh_program("ssh"));
    ssh.current_dir(dir.path()).args(["-F", "ssh_config"]);
    if let Some(prompt) = prompt {
        prompt.configure(&mut ssh).map_err(|_| SshFailure::Local)?;
    }
    ssh.args(args)
        .env("LC_ALL", "C")
        .stdin(if script.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(if script.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut process = ssh.spawn().map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            SshFailure::ClientMissing
        } else {
            SshFailure::Local
        }
    })?;
    let mut stderr = process.stderr.take().ok_or(SshFailure::Local)?;
    let mut stdin = process.stdin.take();
    let mut stdout = process.stdout.take();
    let diagnostics = async {
        let mut first = Vec::new();
        (&mut stderr)
            .take(16 * 1024)
            .read_to_end(&mut first)
            .await?;
        tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await?;
        Ok(first)
    };
    let transfer = async move {
        if let (Some(script), Some(mut stdin)) = (script, stdin.take())
            && let Err(error) = stdin.write_all(script).await
            && error.kind() != io::ErrorKind::BrokenPipe
        {
            return Err(error);
        }
        Ok(())
    };
    let data = async {
        let mut bytes = Vec::new();
        if let Some(stdout) = stdout.take() {
            stdout.take(512 * 1024 + 1).read_to_end(&mut bytes).await?;
            if bytes.len() > 512 * 1024 {
                return Err(io::Error::other("Salida SSH demasiado grande"));
            }
        }
        Ok(bytes)
    };
    let timeout = if script.is_some() { 45 } else { 18 };
    match time::timeout(Duration::from_secs(timeout), async {
        let (status, diagnostics, stdout, ()) =
            tokio::try_join!(process.wait(), diagnostics, data, transfer)?;
        Ok(SshOutput {
            status,
            diagnostics,
            stdout,
        })
    })
    .await
    {
        Ok(result) => result.map_err(|_: io::Error| SshFailure::Local),
        Err(_) => {
            let _ = process.kill().await;
            Err(SshFailure::Timeout)
        }
    }
}

fn classify_failure(stderr: &[u8]) -> &'static str {
    let output = String::from_utf8_lossy(stderr);
    let lines = output
        .lines()
        .map(|line| line.trim().to_ascii_lowercase())
        .collect::<Vec<_>>();
    if lines
        .iter()
        .any(|line| line == "host key verification failed.")
    {
        "host_key"
    } else if lines
        .iter()
        .any(|line| line.contains(": permission denied (") && line.ends_with(")."))
    {
        "authentication"
    } else if lines
        .iter()
        .any(|line| line.starts_with("ssh: could not resolve hostname "))
    {
        "dns"
    } else if lines.iter().any(|line| {
        line.starts_with("ssh: connect to host ") && line.ends_with(": connection refused")
    }) {
        "refused"
    } else if lines.iter().any(|line| {
        line.starts_with("ssh: connect to host ")
            && (line.ends_with(": connection timed out") || line.ends_with(": operation timed out"))
    }) {
        "timeout"
    } else if lines.iter().any(|line| {
        line.starts_with("ssh: connect to host ")
            && (line.ends_with(": no route to host") || line.ends_with(": network is unreachable"))
    }) {
        "unreachable"
    } else {
        "failed"
    }
}

async fn run_operation(
    target: &ServerInput,
    relay: Option<&ServerInput>,
    password: Option<&str>,
    script: Option<&[u8]>,
) -> Result<SshOutput, SshFailure> {
    let dir = ssh_config(target, relay, false).map_err(|_| SshFailure::Local)?;
    let args: &[&str] = if script.is_some() {
        &["-T", "orq-target", "/usr/bin/python3 -I -"]
    } else {
        &["-nT", "orq-target", "true"]
    };
    if let Some(password) = password {
        let prompt = PasswordPrompt::new().await.map_err(|_| SshFailure::Local)?;
        let attempt = exchange(&dir, args, Some(&prompt), script);
        tokio::pin!(attempt);
        tokio::select! {
            result = &mut attempt => result,
            _ = prompt.reply(password) => attempt.await,
        }
    } else {
        exchange(&dir, args, None, script).await
    }
}

fn outcome_status(outcome: &Result<SshOutput, SshFailure>) -> &'static str {
    match outcome {
        Ok(result) if result.status.success() => "ok",
        Ok(result) if result.status.code() == Some(255) => classify_failure(&result.diagnostics),
        Ok(_) => "remote_command",
        Err(SshFailure::ClientMissing) => "client_missing",
        Err(SshFailure::Timeout) => "timeout",
        Err(SshFailure::Local) => "local_error",
    }
}

async fn probe(
    target: &ServerInput,
    relay: Option<&ServerInput>,
    password: Option<&str>,
) -> &'static str {
    outcome_status(&run_operation(target, relay, password, None).await)
}

async fn read_host_key(target: &ServerInput, relay: Option<&ServerInput>) -> Api<HostKey> {
    let local = || unavailable("No se pudo preparar la detección de la clave SSH.");
    let dir = ssh_config(target, relay, true).map_err(|_| local())?;
    // OpenSSH records the candidate during key exchange. The destination receives
    // no user credentials or command, and the bastion only uses its pinned key.
    let attempt = exchange(&dir, &["-nNT", "orq-target"], None, None).await;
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

pub(crate) const TERMINAL_READY_FILE: &str = "terminal-ready";

pub async fn terminal_command(
    app: &App,
    session: &str,
    server_id: &str,
    revision: &str,
    password: Option<String>,
) -> Api<(portable_pty::CommandBuilder, tempfile::TempDir, String)> {
    if app.db.chat_folder(session)?.is_some() {
        return Err(bad(
            "La terminal SSH todavía no admite la carpeta vinculada. Usá el editor SSH del chat.",
        ));
    }
    let password = test_password(Some(Json(TestInput { password })))?;
    let id = app
        .db
        .chat_server_id(session)?
        .ok_or_else(|| bad("Seleccioná un chat vinculado a un VPS."))?;
    if id != server_id {
        return Err(conflict(
            "La conexión SSH cambió. Revisá y confirmá el destino.",
        ));
    }
    let (target, relay, _operation) = start_operation(app, &id, password.is_some())?;
    let reviewed = patches::ChatPatchTarget::new(&target, relay.as_ref());
    if reviewed.revision != revision {
        return Err(conflict(
            "La conexión SSH cambió. Revisá y confirmá el destino.",
        ));
    }
    let config = ssh_config(&target, relay.as_ref(), false)
        .map_err(|_| unavailable("No se pudo preparar la configuración SSH local."))?;
    let mut command = portable_pty::CommandBuilder::new(ssh_program("ssh"));
    command.cwd(config.path());
    command.args(["-F", "ssh_config", "-tt", "-e", "none"]);
    // Only the target client runs this post-authentication hook. The fixed command writes
    // into its private working directory, not into the PTY. SSH escapes remain disabled.
    command.args(["-o", "PermitLocalCommand=yes", "-o"]);
    command.arg(format!("LocalCommand=echo ready > {TERMINAL_READY_FILE}"));
    if let Some(secret) = password {
        let askpass = PasswordPrompt::new()
            .await
            .map_err(|_| unavailable("No se pudo preparar la autenticación SSH."))?;
        command.args(PasswordPrompt::args());
        for (name, value) in askpass
            .env()
            .map_err(|_| unavailable("No se pudo preparar la autenticación SSH."))?
        {
            command.env(name, value);
        }
        let shutdown = app.shutdown.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = shutdown.cancelled() => {}
                _ = time::timeout(Duration::from_secs(25), askpass.reply(&secret)) => {}
            }
        });
    }
    command.arg("orq-target");
    let label = format!(
        "{} · {}@{}:{}",
        target.name, target.username, target.host, target.port
    );
    Ok((command, config, label))
}
