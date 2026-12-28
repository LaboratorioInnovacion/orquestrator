use super::{editor, git_actions, require_live};
use crate::{Api, App, bad, conflict, db::improvement::ImprovementTask, missing, unavailable};
use axum::{
    Json, Router,
    extract::{Path, State},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::{Path as FilePath, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    process::{Child, Command},
    time,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const OUTPUT_LIMIT: usize = 128 * 1024;
const CHECK_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Default)]
pub struct ImprovementRunner(Mutex<Option<ActiveCheck>>);

struct ActiveCheck {
    id: String,
    task: String,
    cancellation: CancellationToken,
}

impl ImprovementRunner {
    pub fn is_running(&self) -> bool {
        self.0.lock().unwrap().is_some()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    repository: String,
    objective: String,
    acceptance: String,
}

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/workbench/improvements", get(list).post(create))
        .route("/workbench/improvements/{id}", get(detail))
        .route("/workbench/improvements/{id}/test", post(start))
        .route("/workbench/improvements/{id}/cancel-test", post(cancel))
}

async fn list(State(app): State<Arc<App>>) -> Api<Json<Vec<ImprovementTask>>> {
    require_live(&app)?;
    Ok(Json(app.db.improvement_tasks()?))
}

async fn create(
    State(app): State<Arc<App>>,
    Json(input): Json<Entry>,
) -> Api<Json<ImprovementTask>> {
    let repository = input.repository.trim();
    let objective = input.objective.trim();
    let acceptance = input.acceptance.trim();
    if objective.is_empty()
        || acceptance.is_empty()
        || objective.len() > 1200
        || acceptance.len() > 1600
    {
        return Err(bad(
            "Completá el objetivo y el criterio de aceptación de la tarea.",
        ));
    }
    let copy = git_actions::prepare_worktree(&app, repository).await?;
    let task = ImprovementTask {
        id: Uuid::new_v4().to_string(),
        repository: repository.to_owned(),
        objective: objective.to_owned(),
        acceptance: acceptance.to_owned(),
        directory: copy.directory,
        branch: copy.branch,
        base_commit: copy.base_commit,
        created_at: String::new(),
        check_state: None,
    };
    app.db.add_improvement(&task)?;
    Ok(Json(
        app.db.improvement_task(&task.id)?.ok_or_else(missing)?,
    ))
}

async fn detail(State(app): State<Arc<App>>, Path(id): Path<String>) -> Api<Json<Value>> {
    require_live(&app)?;
    let task = app.db.improvement_task(&id)?.ok_or_else(missing)?;
    let check = app.db.latest_improvement_check(&id)?;
    let proposal = app.db.latest_improvement_proposal(&id)?;
    Ok(Json(json!({"task":task,"check":check,"proposal":proposal})))
}

pub(super) fn task_directory(app: &App, directory: &str) -> Api<PathBuf> {
    let home = app
        .project_worktrees
        .canonicalize()
        .map_err(|_| missing())?;
    let directory = FilePath::new(directory)
        .canonicalize()
        .map_err(|_| missing())?;
    if directory.parent() != Some(home.as_path()) {
        return Err(conflict("La copia de trabajo cambió de ubicación."));
    }
    Ok(directory)
}

fn check_directory(app: &App, directory: &str) -> Api<PathBuf> {
    let directory = task_directory(app, directory)?;
    let name = directory
        .to_str()
        .ok_or_else(|| bad("La ruta de la copia no es UTF-8."))?;
    let manifest = editor::resolve(name, "rust-mvp/Cargo.toml").map_err(|_| {
        bad("La copia necesita el manifiesto rust-mvp/Cargo.toml para correr este perfil.")
    })?;
    if !manifest.is_file() {
        return Err(bad("El manifiesto de pruebas no es un archivo."));
    }
    Ok(directory)
}

fn check_target(app: &App, task: &ImprovementTask) -> Api<PathBuf> {
    let home = app
        .project_worktrees
        .canonicalize()
        .map_err(|_| missing())?;
    let targets = home.join(".test-targets");
    std::fs::create_dir_all(&targets)
        .map_err(|_| unavailable("No se pudo preparar el directorio de compilación."))?;
    if targets.canonicalize().ok().as_deref() != Some(targets.as_path()) {
        return Err(conflict(
            "El directorio de compilación cambió de ubicación.",
        ));
    }
    let target = targets.join(&task.id);
    std::fs::create_dir_all(&target).map_err(|_| {
        unavailable("No se pudo preparar el directorio de compilación de la tarea.")
    })?;
    if target.canonicalize().ok().as_deref() != Some(target.as_path()) {
        return Err(conflict(
            "El directorio de compilación de la tarea cambió de ubicación.",
        ));
    }
    Ok(target)
}

async fn start(State(app): State<Arc<App>>, Path(id): Path<String>) -> Api<Json<Value>> {
    require_live(&app)?;
    let task = app.db.improvement_task(&id)?.ok_or_else(missing)?;
    let directory = check_directory(&app, &task.directory)?;
    let target = check_target(&app, &task)?;
    let check = Uuid::new_v4().to_string();
    let cancellation = app.shutdown.child_token();
    let _operation = super::improvement_proposals::APPLY.lock().await;
    {
        let mut active = app.improvement_runner.0.lock().unwrap();
        if active.is_some() {
            return Err(conflict("Ya hay una prueba de mejora en curso."));
        }
        app.db.start_improvement_check(&check, &id)?;
        *active = Some(ActiveCheck {
            id: check.clone(),
            task: id,
            cancellation: cancellation.clone(),
        });
    }
    let result = json!({"id":check});
    tokio::spawn(async move {
        let state = run_check(&app, &check, &directory, &target, cancellation).await;
        if app.db.finish_improvement_check(&check, state).is_err() {
            eprintln!("No se pudo guardar el resultado de la prueba de mejora.");
        }
        app.improvement_runner.0.lock().unwrap().take();
    });
    Ok(Json(result))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cancellation {
    check: String,
}

async fn cancel(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(input): Json<Cancellation>,
) -> Api<Json<Value>> {
    let active = app.improvement_runner.0.lock().unwrap();
    let check = active
        .as_ref()
        .filter(|entry| entry.task == id && entry.id == input.check)
        .ok_or_else(|| conflict("El intento de prueba ya cambió."))?;
    check.cancellation.cancel();
    Ok(Json(json!({"cancelled":true})))
}

async fn run_check(
    app: &App,
    check: &str,
    directory: &FilePath,
    target: &FilePath,
    cancellation: CancellationToken,
) -> &'static str {
    let mut command = Command::new("cargo");
    command
        .args(["test", "--locked", "--manifest-path", "rust-mvp/Cargo.toml"])
        .current_dir(directory)
        .env("CARGO_TERM_COLOR", "never")
        .env("CARGO_TARGET_DIR", target)
        .env_remove("OPENAI_API_KEY")
        .env_remove("OPENCODE_SERVER_PASSWORD")
        .env_remove("ORQUESTOR_PARENT_TOKEN")
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN")
        .env_remove("SSH_AUTH_SOCK")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);

    if cancellation.is_cancelled() {
        return "cancelled";
    }
    let Ok(mut child) = command.spawn() else {
        let _ = app.db.append_improvement_output(
            check,
            "No se pudo abrir Cargo. Revisá que Rust y Cargo estén disponibles.\n".as_bytes(),
            false,
        );
        return "failed";
    };
    let pid = child.id();
    let mut stdout = child.stdout.take().expect("stdout piped");
    let mut stderr = child.stderr.take().expect("stderr piped");
    let mut out = [0; 8192];
    let mut err = [0; 8192];
    let mut stdout_done = false;
    let mut stderr_done = false;
    let mut exit = None;
    let mut remaining = OUTPUT_LIMIT;
    let mut truncated = false;
    let deadline = time::sleep(CHECK_TIMEOUT);
    tokio::pin!(deadline);

    let interrupted = loop {
        if stdout_done
            && stderr_done
            && let Some(success) = exit
        {
            return if success { "passed" } else { "failed" };
        }
        let (read, buffer, eof) = tokio::select! {
            _ = cancellation.cancelled() => break "cancelled",
            _ = &mut deadline => break "timed_out",
            result = child.wait(), if exit.is_none() => {
                match result {
                    Ok(status) => exit = Some(status.success()),
                    Err(_) => break "failed",
                }
                continue;
            }
            count = stdout.read(&mut out), if !stdout_done => (count, &out, &mut stdout_done),
            count = stderr.read(&mut err), if !stderr_done => (count, &err, &mut stderr_done),
        };
        let Ok(count) = read else { break "failed" };
        if count == 0 {
            *eof = true;
            continue;
        }
        let captured = count.min(remaining);
        let clipped = captured < count;
        if (captured != 0 || (clipped && !truncated))
            && app
                .db
                .append_improvement_output(check, &buffer[..captured], clipped)
                .is_err()
        {
            break "failed";
        }
        truncated |= clipped;
        remaining -= captured;
    };
    stop_check(&mut child, pid).await;
    interrupted
}

async fn stop_check(child: &mut Child, pid: Option<u32>) {
    if let Some(pid) = pid {
        #[cfg(unix)]
        let mut command = {
            let mut command = Command::new("kill");
            command.args(["-KILL", "--", &format!("-{pid}")]);
            command
        };
        #[cfg(windows)]
        let mut command = {
            let mut command = Command::new("taskkill.exe");
            command.args(["/T", "/F", "/PID", &pid.to_string()]);
            command
        };
        #[cfg(any(unix, windows))]
        let _ = time::timeout(
            Duration::from_secs(4),
            command
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .status(),
        )
        .await;
    }
    let _ = child.kill().await;
}
