pub(crate) mod editor;
mod git_actions;
mod improvement;
mod improvement_agent;
mod improvement_delivery;
mod improvement_profiles;
mod improvement_proposals;
mod improvement_selection;
pub use improvement::ImprovementRunner;

pub fn improvement_application_in_progress() -> bool {
    improvement_proposals::APPLY.try_lock().is_err()
}

use crate::{Api, App, Provider, bad, conflict, missing, unavailable};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use portable_pty::{ChildKiller, CommandBuilder, PtySize, native_pty_system};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    io::{Read, Write},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    process::Command,
    sync::{Notify, mpsc},
    time,
};
use uuid::Uuid;

const BUFFER: usize = 256 * 1024;
const MAX_TERMINALS: usize = 4;

#[derive(Default)]
pub struct Terminals(Mutex<HashMap<String, Arc<Terminal>>>);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
enum SshStatus {
    Pending,
    Active,
}

struct SshSession {
    server_id: String,
    config: tempfile::TempDir,
    exited: AtomicBool,
}

#[derive(Default)]
struct Output {
    next: u64,
    bytes: VecDeque<u8>,
    closed: bool,
}

struct Terminal {
    label: String,
    output: Mutex<Output>,
    changed: Notify,
    commands: mpsc::Sender<Control>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    ssh: Option<SshSession>,
    session: Option<String>,
}

impl Terminal {
    fn ssh_status(&self) -> Option<(&str, SshStatus)> {
        let ssh = self.ssh.as_ref()?;
        let output = self.output.lock().unwrap();
        if output.closed || ssh.exited.load(Ordering::Acquire) {
            return None;
        }
        let ready = ssh.config.path().join(crate::servers::TERMINAL_READY_FILE);
        Some((
            &ssh.server_id,
            if ready.is_file() {
                SshStatus::Active
            } else {
                SshStatus::Pending
            },
        ))
    }

    fn close(&self) {
        let mut output = self.output.lock().unwrap();
        if !output.closed {
            output.closed = true;
            let _ = self.killer.lock().unwrap().kill();
            self.changed.notify_waiters();
        }
        let _ = self.commands.try_send(Control::Close);
    }
}

impl Terminals {
    fn ssh_status(&self) -> BTreeMap<String, SshStatus> {
        let terminals = self.0.lock().unwrap();
        let mut statuses = BTreeMap::new();
        for (id, status) in terminals
            .values()
            .filter_map(|terminal| terminal.ssh_status())
        {
            let saved = statuses.entry(id.to_owned()).or_insert(status);
            *saved = (*saved).max(status);
        }
        statuses
    }

    pub fn close_all(&self) {
        let mut terminals = self.0.lock().unwrap();
        for (_, terminal) in terminals.drain() {
            terminal.close();
        }
    }
}

enum Control {
    Input(Vec<u8>),
    Resize(PtySize),
    Close,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Target {
    Local {
        directory: Option<String>,
    },
    ChatLocal {
        session: String,
    },
    Ssh {
        session: String,
        server_id: String,
        revision: String,
        password: Option<String>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Size {
    rows: u16,
    cols: u16,
}

impl Size {
    fn validate(self) -> Api<PtySize> {
        if !(3..=240).contains(&self.rows) || !(10..=400).contains(&self.cols) {
            return Err(bad("El tamaño del terminal no es válido."));
        }
        Ok(PtySize {
            rows: self.rows,
            cols: self.cols,
            pixel_width: 0,
            pixel_height: 0,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    target: Target,
    size: Size,
}

#[derive(Serialize)]
struct Descriptor {
    id: String,
    label: String,
    closed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    session: Option<String>,
}

#[derive(Deserialize)]
struct Cursor {
    #[serde(default)]
    after: u64,
}

#[derive(Serialize)]
struct Snapshot {
    cursor: u64,
    data: String,
    gap: bool,
    closed: bool,
    label: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    data: String,
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/terminals", get(list).post(start))
        .route("/terminals/ssh-status", get(ssh_status))
        .route("/terminals/{id}", get(poll).delete(close))
        .route("/terminals/{id}/input", post(write))
        .route("/terminals/{id}/resize", post(resize))
        .route("/workbench/git", post(git))
        .merge(git_actions::routes())
        .merge(improvement::routes())
        .merge(improvement_delivery::routes())
        .merge(improvement_proposals::routes())
        .layer(DefaultBodyLimit::max(16384))
        .merge(editor::routes())
}

fn local_directory(input: Option<&str>) -> Api<PathBuf> {
    let directory = input.map(str::trim).filter(|s| !s.is_empty());
    let path = match directory {
        Some(value) => PathBuf::from(value),
        None => std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)
            .ok_or_else(|| bad("Ingresá una carpeta local."))?,
    };
    if !path.is_absolute() {
        return Err(bad("Usá la ruta absoluta de la carpeta local."));
    }
    if !path.is_dir() {
        return Err(bad("No se encontró esa carpeta local."));
    }
    Ok(path)
}

pub(crate) fn remote_folder(input: &str) -> Api<String> {
    if !input.starts_with('/') || input.len() > 4096 {
        return Err(bad("Usá una ruta absoluta del VPS."));
    }
    let parts: Vec<_> = input.split('/').filter(|part| !part.is_empty()).collect();
    if parts.is_empty()
        || parts
            .iter()
            .any(|part| part.len() > 255 || !editor::safe_component(part))
    {
        return Err(bad(
            "Elegí una carpeta válida del VPS fuera de las rutas reservadas.",
        ));
    }
    Ok(format!("/{}", parts.join("/")))
}

fn canonical_folder(path: &str) -> Api<String> {
    let valid = |path: &str| {
        path.len() <= 4096 && !path.chars().any(char::is_control) && path.trim() == path
    };
    if path.is_empty() || !valid(path) {
        return Err(bad("Elegí una ruta absoluta válida para la carpeta local."));
    }
    editor::resolve(path, "")?
        .into_os_string()
        .into_string()
        .ok()
        .filter(|path| valid(path))
        .ok_or_else(|| bad("La ruta local resuelta no es compatible."))
}

pub(crate) async fn canonical_chat_folder(path: String) -> Api<String> {
    editor::blocking(move || canonical_folder(&path)).await
}

fn ensure_same_folder(path: &str) -> Api<()> {
    if canonical_folder(path).is_ok_and(|resolved| resolved == path) {
        Ok(())
    } else {
        Err(conflict(
            "La carpeta vinculada ya no existe, no es accesible o cambió de ubicación.",
        ))
    }
}

pub(crate) async fn local_chat_folder(app: &App, session: &str) -> Api<String> {
    let folder = app
        .db
        .chat_folder(session)?
        .ok_or_else(|| bad("El chat no tiene una carpeta local vinculada."))?;
    if folder.server_id.is_some() {
        return Err(bad("La carpeta vinculada pertenece a un servidor SSH."));
    }
    editor::blocking(move || {
        ensure_same_folder(&folder.directory)?;
        Ok(folder.directory)
    })
    .await
}

pub(crate) async fn editor_directory(
    app: &App,
    session: Option<&str>,
    directory: String,
) -> Api<String> {
    if let Some(session) = session {
        let root = local_chat_folder(app, session).await?;
        if root != directory {
            return Err(conflict(
                "La ruta solicitada no coincide con la carpeta vinculada.",
            ));
        }
    }
    Ok(directory)
}

const CHAT_SHELL_FLAG: &str = "--internal-chat-shell";

pub(crate) fn maybe_run_chat_shell() {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(CHAT_SHELL_FLAG)) {
        return;
    }
    let mut run = || -> std::io::Result<i32> {
        let Some(path) = args.next().and_then(|path| path.into_string().ok()) else {
            return Err(std::io::Error::other("Falta la carpeta vinculada."));
        };
        let check = || std::io::Error::other("No se pudo abrir la carpeta vinculada.");
        ensure_same_folder(&path).map_err(|_| check())?;
        std::env::set_current_dir(&path)?;
        if std::env::current_dir()?.canonicalize()? != PathBuf::from(&path) {
            return Err(check());
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            let shell = args.next().unwrap_or_else(|| "/bin/sh".into());
            Err(std::process::Command::new(shell).arg("-i").exec())
        }
        #[cfg(windows)]
        {
            let status = std::process::Command::new("powershell.exe")
                .arg("-NoLogo")
                .status()?;
            Ok(status.code().unwrap_or(1))
        }
    };
    std::process::exit(run().unwrap_or_else(|error| {
        eprintln!("No se inició la terminal de la carpeta vinculada: {error}");
        1
    }));
}

fn require_live(app: &App) -> Api<()> {
    if matches!(&app.provider, Provider::Demo) {
        return Err(bad(
            "Abrí Orquestrator en modo normal para usar terminales y Git.",
        ));
    }
    if app.shutdown.is_cancelled() {
        return Err(unavailable("El motor se está cerrando."));
    }
    Ok(())
}

async fn list(State(app): State<Arc<App>>) -> Json<Vec<Descriptor>> {
    let mut results: Vec<_> = app
        .terminals
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|(id, terminal)| Descriptor {
            id: id.clone(),
            label: terminal.label.clone(),
            closed: terminal.output.lock().unwrap().closed,
            session: terminal.session.clone(),
        })
        .collect();
    results.sort_by(|a, b| a.label.cmp(&b.label).then_with(|| a.id.cmp(&b.id)));
    Json(results)
}

async fn ssh_status(State(app): State<Arc<App>>) -> Json<BTreeMap<String, SshStatus>> {
    Json(app.terminals.ssh_status())
}

async fn start(State(app): State<Arc<App>>, Json(input): Json<Start>) -> Api<Json<Descriptor>> {
    require_live(&app)?;
    let size = input.size.validate()?;
    let (mut command, ssh, label, session) = match input.target {
        Target::Local { directory } => {
            let cwd = local_directory(directory.as_deref())?;
            let mut command = if cfg!(windows) {
                let mut command = CommandBuilder::new("powershell.exe");
                command.arg("-NoLogo");
                command
            } else {
                let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into());
                CommandBuilder::new(shell)
            };
            command.cwd(&cwd);
            (command, None, format!("Local · {}", cwd.display()), None)
        }
        Target::ChatLocal { session } => {
            let cwd = local_chat_folder(&app, &session).await?;
            // The PTY launcher can fall back to HOME if cwd disappears. The
            // child instead validates and enters the folder before starting a shell.
            let executable = std::env::current_exe()
                .map_err(|_| unavailable("No se pudo iniciar la terminal local."))?;
            let mut command = CommandBuilder::new(executable);
            command.arg(CHAT_SHELL_FLAG);
            command.arg(&cwd);
            #[cfg(unix)]
            command.arg(std::env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into()));
            (command, None, format!("Local · {cwd}"), Some(session))
        }
        Target::Ssh {
            session,
            server_id,
            revision,
            password,
        } => {
            let (command, config, label) =
                crate::servers::terminal_command(&app, &session, &server_id, &revision, password)
                    .await?;
            (
                command,
                Some(SshSession {
                    server_id,
                    config,
                    exited: AtomicBool::new(false),
                }),
                label,
                None,
            )
        }
    };
    command.env("TERM", "xterm-256color");
    for variable in [
        "ORQUESTOR_PARENT_TOKEN",
        "OPENCODE_SERVER_PASSWORD",
        "TAURI_SIGNING_PRIVATE_KEY",
        "TAURI_SIGNING_PRIVATE_KEY_PASSWORD",
    ] {
        command.env_remove(variable);
    }
    let descriptor = tokio::task::spawn_blocking(move || {
        let mut terminals = app.terminals.0.lock().unwrap();
        require_live(&app)?;
        terminals.retain(|_, terminal| !terminal.output.lock().unwrap().closed);
        if terminals.len() >= MAX_TERMINALS {
            return Err(conflict(
                "Cerrá una terminal antes de abrir otra. El límite es cuatro.",
            ));
        }
        let terminal = launch(command, ssh, label.clone(), session.clone(), size).map_err(|_| {
            unavailable(
                "No se pudo iniciar la terminal. Para un VPS, verificá que OpenSSH esté instalado.",
            )
        })?;
        let id = Uuid::new_v4().to_string();
        terminals.insert(id.clone(), terminal);
        Ok(Descriptor {
            id,
            label,
            closed: false,
            session,
        })
    })
    .await
    .map_err(|_| unavailable("No se pudo iniciar la terminal."))??;
    Ok(Json(descriptor))
}

fn launch(
    command: CommandBuilder,
    ssh: Option<SshSession>,
    label: String,
    session: Option<String>,
    size: PtySize,
) -> Result<Arc<Terminal>, Box<dyn std::error::Error>> {
    let pair = native_pty_system().openpty(size)?;
    let mut reader = pair.master.try_clone_reader()?;
    let mut writer = pair.master.take_writer()?;
    let child = pair.slave.spawn_command(command)?;
    drop(pair.slave);
    let (commands, mut control) = mpsc::channel(64);
    let terminal = Arc::new(Terminal {
        label,
        output: Mutex::new(Output::default()),
        changed: Notify::new(),
        commands,
        killer: Mutex::new(child.clone_killer()),
        ssh,
        session,
    });
    let mut reader_child = Some(child);
    if terminal.ssh.is_some() {
        // A proxy or the PTY may still have open handles after the SSH client exits.
        // Track that exit independently, without discarding unread terminal output.
        let mut child = reader_child.take().unwrap();
        let connection = terminal.clone();
        std::thread::spawn(move || {
            let _ = child.wait();
            if let Some(ssh) = &connection.ssh {
                ssh.exited.store(true, Ordering::Release);
            }
        });
    }
    let incoming = terminal.clone();
    std::thread::spawn(move || {
        let mut buffer = [0; 8192];
        loop {
            let length = match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(length) => length,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            let mut output = incoming.output.lock().unwrap();
            output.bytes.extend(&buffer[..length]);
            output.next += length as u64;
            let excess = output.bytes.len().saturating_sub(BUFFER);
            output.bytes.drain(..excess);
            incoming.changed.notify_waiters();
        }
        if let Some(mut child) = reader_child {
            let _ = child.wait();
        }
        incoming.output.lock().unwrap().closed = true;
        incoming.changed.notify_waiters();
        let _ = incoming.commands.try_send(Control::Close);
    });
    std::thread::spawn(move || {
        while let Some(event) = control.blocking_recv() {
            match event {
                Control::Input(bytes) => {
                    if writer
                        .write_all(&bytes)
                        .and_then(|_| writer.flush())
                        .is_err()
                    {
                        break;
                    }
                }
                Control::Resize(size) => {
                    let _ = pair.master.resize(size);
                }
                Control::Close => break,
            }
        }
    });
    Ok(terminal)
}

fn lookup(app: &App, id: &str) -> Api<Arc<Terminal>> {
    app.terminals
        .0
        .lock()
        .unwrap()
        .get(id)
        .cloned()
        .ok_or_else(missing)
}

async fn poll(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(cursor): Query<Cursor>,
) -> Api<Json<Snapshot>> {
    let terminal = lookup(&app, &id)?;
    let notified = terminal.changed.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();
    let wait = {
        let output = terminal.output.lock().unwrap();
        cursor.after == output.next && !output.closed
    };
    if wait {
        tokio::select! {
            _ = &mut notified => (),
            _ = app.shutdown.cancelled() => (),
            _ = time::sleep(Duration::from_secs(15)) => (),
        }
    }
    let output = terminal.output.lock().unwrap();
    let first = output.next - output.bytes.len() as u64;
    let offset = cursor.after.clamp(first, output.next) - first;
    let data: Vec<u8> = output.bytes.iter().skip(offset as usize).copied().collect();
    Ok(Json(Snapshot {
        cursor: output.next,
        data: STANDARD.encode(data),
        gap: cursor.after < first,
        closed: output.closed,
        label: terminal.label.clone(),
    }))
}

fn submit(app: &App, id: &str, control: Control) -> Api<Json<Value>> {
    let terminal = lookup(app, id)?;
    if terminal.output.lock().unwrap().closed {
        return Err(conflict("La terminal ya se cerró."));
    }
    terminal
        .commands
        .try_send(control)
        .map_err(|_| unavailable("La terminal todavía está procesando la entrada."))?;
    Ok(Json(json!({"accepted":true})))
}

async fn write(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(input): Json<Input>,
) -> Api<Json<Value>> {
    let bytes = input.data.into_bytes();
    if bytes.is_empty() || bytes.len() > 8192 {
        return Err(bad("La entrada del terminal supera el tamaño permitido."));
    }
    submit(&app, &id, Control::Input(bytes))
}

async fn resize(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(size): Json<Size>,
) -> Api<Json<Value>> {
    submit(&app, &id, Control::Resize(size.validate()?))
}

async fn close(State(app): State<Arc<App>>, Path(id): Path<String>) -> Api<Json<Value>> {
    let terminal = app
        .terminals
        .0
        .lock()
        .unwrap()
        .remove(&id)
        .ok_or_else(missing)?;
    terminal.close();
    Ok(Json(json!({"closed":true})))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum GitView {
    Status,
    Diff,
    Staged,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GitRequest {
    directory: Option<String>,
    view: GitView,
    file: Option<String>,
    session: Option<String>,
}

async fn git(State(app): State<Arc<App>>, Json(input): Json<GitRequest>) -> Api<Json<Value>> {
    require_live(&app)?;
    let bound;
    let directory = if let Some(session) = input.session.as_deref() {
        bound = editor_directory(&app, Some(session), input.directory.unwrap_or_default()).await?;
        Some(bound.as_str())
    } else {
        input.directory.as_deref()
    };
    let path = local_directory(directory)?;
    if let Some(file) = input.file.as_deref() {
        let resolved = editor::resolve(directory.unwrap_or_default(), file)?;
        if !resolved.is_file() {
            return Err(bad("Elegí un archivo para consultar sus cambios."));
        }
    }
    let args: &[&str] = match input.view {
        GitView::Status => &["status", "--short", "--branch"],
        GitView::Diff => &["diff", "--no-ext-diff", "--no-textconv", "--no-color", "--"],
        GitView::Staged => &[
            "diff",
            "--cached",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--",
        ],
    };
    let mut process = git_command(&path);
    process.args(args);
    if let Some(file) = input.file.as_deref() {
        if matches!(input.view, GitView::Status) {
            process.arg("--");
        }
        process.arg(file);
    }
    let (buffer, truncated) = git_output(process).await?;
    Ok(Json(json!({
        "directory": path.to_string_lossy(),
        "text": String::from_utf8_lossy(&buffer),
        "truncated": truncated
    })))
}

fn git_command(path: &std::path::Path) -> Command {
    let mut process = Command::new("git");
    process
        .args([
            "--no-pager",
            "--no-optional-locks",
            "--literal-pathspecs",
            "-c",
            "core.fsmonitor=false",
        ])
        .env("GIT_TERMINAL_PROMPT", "0")
        .arg("-C")
        .arg(path);
    process
}

async fn git_output(process: Command) -> Api<(Vec<u8>, bool)> {
    run_git(
        process,
        "Git no pudo abrir ese repositorio local. Revisá la carpeta y sus permisos.",
    )
    .await
}

async fn run_git(process: Command, error_message: &'static str) -> Api<(Vec<u8>, bool)> {
    run_git_with_timeout(process, error_message, Duration::from_secs(12)).await
}

async fn run_git_with_timeout(
    process: Command,
    error_message: &'static str,
    timeout: Duration,
) -> Api<(Vec<u8>, bool)> {
    run_git_with_input(process, error_message, timeout, std::process::Stdio::null()).await
}

async fn run_git_with_input(
    mut process: Command,
    error_message: &'static str,
    timeout: Duration,
    input: std::process::Stdio,
) -> Api<(Vec<u8>, bool)> {
    process
        .stdin(input)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let mut child = process
        .spawn()
        .map_err(|_| unavailable("Instalá Git en el equipo que ejecuta Orquestrator."))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| unavailable("No se pudo leer la salida de Git."))?;
    let mut buffer = Vec::new();
    let result = time::timeout(timeout, async {
        (&mut stdout)
            .take(128 * 1024 + 1)
            .read_to_end(&mut buffer)
            .await?;
        drop(stdout);
        if buffer.len() > 128 * 1024 {
            let _ = child.kill().await;
            return Ok(None);
        }
        child.wait().await.map(Some)
    })
    .await
    .map_err(|_| unavailable("Git tardó demasiado en responder."))?
    .map_err(|_| unavailable("No se pudo completar la consulta de Git."))?;
    if result.is_some_and(|status| !status.success()) {
        return Err(bad(error_message));
    }
    let truncated = result.is_none();
    buffer.truncate(128 * 1024);
    Ok((buffer, truncated))
}
