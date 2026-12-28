use super::{
    editor, git_actions, git_command, git_output,
    improvement_proposals::{APPLY, apply_changes, verify_branch},
    require_live, run_git_with_timeout,
};
use crate::{
    Api, App, bad, conflict,
    db::improvement::{ImprovementProposal, ImprovementTask},
    missing, unavailable,
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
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
    session_id: Option<String>,
}

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/workbench/improvements", get(list).post(create))
        .route("/workbench/improvements/{id}", get(detail))
        .route("/workbench/improvements/{id}/test", post(start))
        .route(
            "/workbench/improvements/{id}/preview-test",
            post(preview_test),
        )
        .route(
            "/workbench/improvements/{id}/agent",
            post(super::improvement_agent::start),
        )
        .route(
            "/workbench/improvements/{id}/agent/resume",
            post(super::improvement_agent::resume),
        )
        .route(
            "/workbench/improvements/{id}/agent/discard",
            post(super::improvement_agent::discard),
        )
        .route("/workbench/improvements/{id}/cancel-test", post(cancel))
}

#[derive(Deserialize)]
struct TaskFilter {
    session: Option<String>,
}

async fn list(
    State(app): State<Arc<App>>,
    Query(filter): Query<TaskFilter>,
) -> Api<Json<Vec<ImprovementTask>>> {
    require_live(&app)?;
    Ok(Json(app.db.improvement_tasks(filter.session.as_deref())?))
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
    if let Some(session) = input.session_id.as_deref()
        && !app.db.exists(session)?
    {
        return Err(missing());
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
        session_id: input.session_id,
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
    test_manifest(&directory)?;
    Ok(directory)
}

pub(super) fn test_manifest(directory: &FilePath) -> Api<&'static str> {
    ["rust-mvp/Cargo.toml", "Cargo.toml"]
        .into_iter()
        .find(|path| check_manifest(directory, path).is_ok())
        .ok_or_else(|| bad("La copia necesita Cargo.toml en la raíz o en rust-mvp."))
}

fn check_manifest(directory: &FilePath, relative: &str) -> Api<()> {
    let name = directory
        .to_str()
        .ok_or_else(|| bad("La ruta de la copia no es UTF-8."))?;
    let manifest = editor::resolve(name, relative)
        .map_err(|_| bad("La copia necesita un manifiesto Cargo.toml para correr este perfil."))?;
    if !manifest.is_file() {
        return Err(bad("El manifiesto de pruebas no es un archivo."));
    }
    Ok(())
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
    let _operation = APPLY.lock().await;
    if app
        .db
        .latest_improvement_proposal(&id)?
        .is_some_and(|proposal| proposal.resumable)
    {
        return Err(conflict(
            "Reanudá o descartá el progreso guardado del agente antes de iniciar otra prueba.",
        ));
    }
    let (check, cancellation) = reserve_check(&app, id, None)?;
    let result = json!({"id":check});
    tokio::spawn(async move {
        let state = run_check(&app, &check, &directory, &target, cancellation).await;
        finish_check(&app, &check, state);
    });
    Ok(Json(result))
}

pub(super) fn reserve_check(
    app: &App,
    task: String,
    preview: Option<(&str, &str, Option<&str>)>,
) -> Api<(String, CancellationToken)> {
    let check = Uuid::new_v4().to_string();
    let cancellation = reserve_improvement(app, task, &check, |task| {
        app.db.start_improvement_check(&check, task, preview)?;
        Ok(())
    })?;
    Ok((check, cancellation))
}

pub(super) fn reserve_improvement(
    app: &App,
    task: String,
    check: &str,
    persist: impl FnOnce(&str) -> Api<()>,
) -> Api<CancellationToken> {
    let mut active = app.improvement_runner.0.lock().unwrap();
    if active.is_some() {
        return Err(conflict("Ya hay una prueba de mejora en curso."));
    }
    let cancellation = app.shutdown.child_token();
    persist(&task)?;
    *active = Some(ActiveCheck {
        id: check.to_owned(),
        task,
        cancellation: cancellation.clone(),
    });
    Ok(cancellation)
}

pub(super) fn finish_check(app: &App, check: &str, state: &str) {
    if app.db.finish_improvement_check(check, state).is_err() {
        eprintln!("No se pudo guardar el resultado de la prueba de mejora.");
    }
    release_improvement(app);
}

pub(super) fn release_improvement(app: &App) {
    app.improvement_runner.0.lock().unwrap().take();
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewRequest {
    proposal: String,
}

async fn preview_test(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(request): Json<PreviewRequest>,
) -> Api<Json<Value>> {
    require_live(&app)?;
    let _operation = APPLY.lock().await;
    if app.improvement_runner.is_running() {
        return Err(conflict("Ya hay una prueba de mejora en curso."));
    }
    let task = app.db.improvement_task(&id)?.ok_or_else(missing)?;
    let proposal = app
        .db
        .latest_improvement_proposal(&id)?
        .ok_or_else(missing)?;
    if proposal.state != "pending" || proposal.id != request.proposal {
        return Err(conflict("La propuesta abierta cambió."));
    }
    check_directory(&app, &task.directory)?;
    verify_branch(&task).await?;
    let revision = clean_revision(FilePath::new(&task.directory)).await?;
    let (check, cancellation) = reserve_check(&app, id, Some((&proposal.id, &revision, None)))?;
    let result = json!({"id":check});
    tokio::spawn(async move {
        let state = run_preview(&app, &check, &task, proposal, &revision, cancellation).await;
        finish_check(&app, &check, state);
    });
    Ok(Json(result))
}

pub(super) async fn clean_revision(source: &FilePath) -> Api<String> {
    let mut git = preview_git(source);
    git.args([
        "status",
        "--porcelain=v1",
        "-z",
        "--untracked-files=all",
        "--ignore-submodules=none",
    ]);
    let (status, truncated) = git_output(git).await?;
    if truncated || !status.is_empty() {
        return Err(conflict(
            "Confirmá o apartá los cambios previos de la copia de trabajo antes de probar una propuesta.",
        ));
    }
    let mut git = preview_git(source);
    git.args(["rev-parse", "--verify", "HEAD"]);
    let (output, _) = git_output(git).await?;
    let revision = String::from_utf8_lossy(&output).trim().to_owned();
    if !matches!(revision.len(), 40 | 64) || !revision.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(bad(
            "Git no devolvió un commit válido para la prueba previa.",
        ));
    }
    Ok(revision)
}

pub(super) fn preview_git(path: &FilePath) -> Command {
    let mut git = git_command(path);
    git.env_remove("GIT_DIR")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE");
    git
}

pub(super) async fn prepare_preview(
    source: &FilePath,
    directory: &FilePath,
    hooks: &FilePath,
    revision: &str,
) -> Api<()> {
    let mut clone = preview_git(source);
    clone
        .args([
            "clone",
            "--quiet",
            "--local",
            "--no-checkout",
            "--no-hardlinks",
            "--no-recurse-submodules",
            "--",
        ])
        .arg(source)
        .arg(directory);
    run_git_with_timeout(
        clone,
        "Git no pudo copiar el repositorio para probar la propuesta.",
        Duration::from_secs(60),
    )
    .await?;
    let mut checkout = preview_git(directory);
    let mut hooks_option = std::ffi::OsString::from("core.hooksPath=");
    hooks_option.push(hooks);
    // Copy only the checkout settings that affect the reviewed file contents.
    for key in ["core.autocrlf", "core.eol"] {
        let mut config = preview_git(source);
        config.args(["config", "--get", key]);
        if let Ok((value, false)) = git_output(config).await {
            let value = String::from_utf8_lossy(&value);
            checkout.args(["-c", &format!("{key}={}", value.trim())]);
        }
    }
    checkout.arg("-c").arg(hooks_option).args([
        "-c",
        "core.longpaths=true",
        "checkout",
        "--quiet",
        "--detach",
        revision,
    ]);
    run_git_with_timeout(
        checkout,
        "Git no pudo abrir el commit para la prueba previa.",
        Duration::from_secs(60),
    )
    .await?;
    Ok(())
}

async fn run_preview(
    app: &App,
    check: &str,
    task: &ImprovementTask,
    proposal: ImprovementProposal,
    revision: &str,
    cancellation: CancellationToken,
) -> &'static str {
    let outcome: Api<&'static str> = async {
        let worktrees = git_actions::worktree_directory(&app.project_worktrees)?;
        let scratch = tempfile::Builder::new()
            .prefix("preview-")
            .tempdir_in(worktrees)
            .map_err(|_| unavailable("No se pudo crear la carpeta de prueba temporal."))?;
        let directory = scratch.path().join("checkout");
        let source = FilePath::new(&task.directory);
        let hooks = scratch.path().join("empty-hooks");
        std::fs::create_dir(&hooks)
            .map_err(|_| unavailable("No se pudo preparar la copia temporal."))?;
        tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Ok("cancelled"),
            prepared = prepare_preview(source, &directory, &hooks, revision) => prepared?,
        };
        test_manifest(&directory)?;
        let patch_directory = directory
            .to_str()
            .ok_or_else(|| bad("La copia temporal no es UTF-8."))?
            .to_owned();
        editor::blocking(move || apply_changes(&patch_directory, proposal.changes)).await?;
        let _ = app.db.append_improvement_output(
            check,
            "Prueba previa en una copia temporal.
"
            .as_bytes(),
            false,
        );
        Ok(run_check(
            app,
            check,
            &directory,
            &scratch.path().join("target"),
            cancellation,
        )
        .await)
    }
    .await;
    match outcome {
        Ok(state) => state,
        Err(error) => {
            let _ = app
                .db
                .append_improvement_output(check, error.1.as_bytes(), false);
            "failed"
        }
    }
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
    let Ok(manifest) = test_manifest(directory) else {
        let _ = app
            .db
            .append_improvement_output(check, b"No se encontro Cargo.toml.", false);
        return "failed";
    };
    cargo_test(
        directory,
        target,
        manifest,
        cancellation,
        |bytes, clipped| {
            app.db
                .append_improvement_output(check, bytes, clipped)
                .is_ok()
        },
    )
    .await
}

pub(super) async fn cargo_test(
    directory: &FilePath,
    target: &FilePath,
    manifest: &str,
    cancellation: CancellationToken,
    mut output: impl FnMut(&[u8], bool) -> bool,
) -> &'static str {
    let mut command = Command::new("cargo");
    command
        .args(["test", "--locked", "--manifest-path", manifest])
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
        output(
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
        if (captured != 0 || (clipped && !truncated)) && !output(&buffer[..captured], clipped) {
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
