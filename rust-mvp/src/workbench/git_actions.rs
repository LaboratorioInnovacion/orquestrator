use super::{
    editor::safe_component, git_command, git_output, local_directory, require_live, run_git,
    run_git_with_timeout,
};
use crate::{Api, App, bad, conflict, unavailable};
use axum::{Json, Router, extract::State, routing::post};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fmt::Write as _, path::Path, sync::Arc, time::Duration};
use tokio::sync::Mutex;
use uuid::Uuid;

pub(super) static MUTATIONS: Mutex<()> = Mutex::const_new(());

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Repository {
    directory: String,
}

#[derive(Serialize)]
struct Change {
    path: String,
    staged: bool,
    unstaged: bool,
    conflicted: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Stage,
    Unstage,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    directory: String,
    path: String,
    action: Action,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Commit {
    directory: String,
    revision: String,
    message: String,
}

#[derive(Serialize)]
struct Review {
    revision: String,
    diff: String,
    summary: String,
}

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/workbench/git/changes", post(changes))
        .route("/workbench/git/worktree", post(create_worktree))
        .route("/workbench/git/index", post(index))
        .route("/workbench/git/review", post(review))
        .route("/workbench/git/commit", post(commit))
}

async fn project(directory: &str) -> Api<std::path::PathBuf> {
    if directory.trim().is_empty() {
        return Err(bad("Ingresá la ruta absoluta del repositorio local."));
    }
    let path = local_directory(Some(directory))?;
    let prefix = checked_output(&path, &["rev-parse", "--show-prefix"]).await?;
    if !prefix.iter().all(|byte| matches!(*byte, b'\r' | b'\n')) {
        return Err(bad("Elegí la carpeta raíz del repositorio de Git."));
    }
    Ok(path)
}

#[derive(Serialize)]
pub(super) struct Worktree {
    pub directory: String,
    pub branch: String,
    pub base_commit: String,
}

pub(super) fn worktree_directory(path: &Path) -> Api<std::path::PathBuf> {
    let value = path.to_str().ok_or_else(|| bad("La ruta de las copias de trabajo no es UTF-8."))?;
    #[cfg(windows)]
    {
        // Git for Windows needs a DOS or UNC path when it records worktree metadata.
        if let Some(unc) = value.strip_prefix(r"\\?\UNC\") {
            return Ok(std::path::PathBuf::from(format!(r"\\{unc}")));
        }
        if let Some(dos) = value.strip_prefix(r"\\?\")
            && dos.as_bytes().get(1..3) == Some(b":\\".as_slice())
        {
            return Ok(std::path::PathBuf::from(dos));
        }
    }
    Ok(std::path::PathBuf::from(value))
}

async fn create_worktree(
    State(app): State<Arc<App>>,
    Json(input): Json<Repository>,
) -> Api<Json<Worktree>> {
    Ok(Json(prepare_worktree(&app, &input.directory).await?))
}

pub(super) async fn prepare_worktree(app: &App, directory: &str) -> Api<Worktree> {
    require_live(app)?;
    let root = project(directory).await?;
    let _guard = MUTATIONS.lock().await;
    let revision = checked_output(&root, &["rev-parse", "--verify", "HEAD"]).await?;
    let base_commit = std::str::from_utf8(&revision)
        .map_err(|_| bad("Git no devolvió un commit válido."))?.trim().to_owned();
    let worktrees = worktree_directory(&app.project_worktrees)?;
    tokio::fs::create_dir_all(&worktrees)
        .await
        .map_err(|_| unavailable("No se pudo crear el directorio de copias de trabajo."))?;
    let id = Uuid::new_v4().simple().to_string();
    let branch = format!("orq/mejora-{}", &id[..12]);
    let path = worktrees.join(&id);
    let directory = path
        .to_str()
        .ok_or_else(|| bad("La ruta de las copias de trabajo no es UTF-8."))?;
    let empty_hooks = tempfile::tempdir_in(&worktrees)
        .map_err(|_| unavailable("No se pudo preparar la copia de trabajo."))?;
    let mut hooks_option = std::ffi::OsString::from("core.hooksPath=");
    hooks_option.push(empty_hooks.path());
    let mut command = git_command(&root);
    command
        .arg("-c")
        .arg(hooks_option)
        .args(["-c", "core.longpaths=true"])
        .args(["worktree", "add", "-b", &branch, "--"])
        .arg(&path)
        .arg(&base_commit);
    let (_, truncated) = run_git_with_timeout(
        command,
        "Git no pudo crear una copia sobre el último commit. Revisá los permisos del repositorio.",
        Duration::from_secs(60),
    )
    .await?;
    if truncated {
        return Err(unavailable(
            "La copia de trabajo superó el límite de salida de Git.",
        ));
    }
    Ok(Worktree { directory: directory.to_owned(), branch, base_commit })
}

async fn read_changes(root: &Path) -> Api<Vec<Change>> {
    let mut command = git_command(root);
    command.args(["status", "--porcelain=v1", "-z", "--no-renames", "--untracked-files=all", "--", "."]);
    let (bytes, truncated) = git_output(command).await?;
    if truncated {
        return Err(bad("Hay demasiados cambios para mostrarlos en el panel de Git."));
    }
    Ok(bytes.split(|byte| *byte == 0).filter_map(|entry| {
        let [index, worktree, b' ', path @ ..] = entry else { return None };
        let path = std::str::from_utf8(path).ok()?;
        if !path.split('/').all(safe_component) {
            return None;
        }
        let conflicted = matches!((*index, *worktree),
            (b'D', b'D') | (b'A', b'A') | (b'U', _) | (_, b'U'));
        Some(Change {
            path: path.to_owned(),
            staged: !matches!(*index, b' ' | b'?'),
            unstaged: *worktree != b' ',
            conflicted,
        })
    }).collect())
}

async fn changes(State(app): State<Arc<App>>, Json(input): Json<Repository>) -> Api<Json<Vec<Change>>> {
    require_live(&app)?;
    Ok(Json(read_changes(&project(&input.directory).await?).await?))
}

async fn index(State(app): State<Arc<App>>, Json(input): Json<Selection>) -> Api<Json<Vec<Change>>> {
    require_live(&app)?;
    let root = project(&input.directory).await?;
    let _guard = MUTATIONS.lock().await;
    let changes = read_changes(&root).await?;
    let matches = changes.iter().any(|change| {
        change.path == input.path && !change.conflicted && match input.action {
            Action::Stage => change.unstaged,
            Action::Unstage => change.staged,
        }
    });
    if !matches {
        return Err(conflict("El archivo cambió de estado. Volvé a consultar Git."));
    }
    let mut command = git_command(&root);
    match input.action {
        Action::Stage => command.args(["add", "--"]),
        Action::Unstage => command.args(["reset", "--quiet", "--"]),
    };
    command.arg(&input.path);
    run_git(command, "Git no pudo cambiar el estado del archivo. Revisá el repositorio desde la terminal.").await?;
    Ok(Json(read_changes(&root).await?))
}

async fn checked_output(root: &Path, arguments: &[&str]) -> Api<Vec<u8>> {
    let mut command = git_command(root);
    command.args(arguments);
    let (output, truncated) = git_output(command).await?;
    if truncated {
        return Err(bad("La revisión supera el límite del panel. Revisá estos cambios en la terminal."));
    }
    Ok(output)
}

async fn revision(root: &Path) -> Api<String> {
    let branch = checked_output(root, &["symbolic-ref", "HEAD"]).await
        .map_err(|_| bad("Seleccioná una rama de Git antes de hacer el commit."))?;
    let head = checked_output(root, &["status", "--porcelain=v2", "--branch", "--untracked-files=no", "--", "."]).await?;
    let head = head.split(|byte| *byte == b'\n').next().unwrap_or_default();
    let staged = checked_output(root, &["diff", "--cached", "--raw", "--no-abbrev", "--no-renames", "-z"]).await?;
    if staged.is_empty() {
        return Err(bad("Prepará al menos un archivo antes de hacer el commit."));
    }
    let mut digest = Sha256::new();
    digest.update(branch);
    digest.update(head);
    digest.update(staged);
    let mut hex = String::with_capacity(64);
    for byte in digest.finalize() {
        write!(&mut hex, "{byte:02x}").expect("hash hexadecimal");
    }
    Ok(hex)
}

async fn review(State(app): State<Arc<App>>, Json(input): Json<Repository>) -> Api<Json<Review>> {
    require_live(&app)?;
    let root = project(&input.directory).await?;
    let _guard = MUTATIONS.lock().await;
    let initial = revision(&root).await?;
    let diff = checked_output(&root, &["diff", "--cached", "--no-ext-diff", "--no-textconv", "--no-color"]).await?;
    let summary = checked_output(&root, &["diff", "--cached", "--stat", "--no-color"]).await?;
    if revision(&root).await? != initial {
        return Err(conflict("Los cambios preparados cambiaron durante la revisión."));
    }
    Ok(Json(Review {
        revision: initial,
        diff: String::from_utf8_lossy(&diff).into_owned(),
        summary: String::from_utf8_lossy(&summary).into_owned(),
    }))
}

async fn commit(State(app): State<Arc<App>>, Json(input): Json<Commit>) -> Api<Json<serde_json::Value>> {
    require_live(&app)?;
    let root = project(&input.directory).await?;
    let message = input.message.trim();
    if message.is_empty() || message.len() > 4096 || message.contains('\0') {
        return Err(bad("Ingresá un mensaje de commit de hasta 4096 bytes."));
    }
    let _guard = MUTATIONS.lock().await;
    if revision(&root).await.ok().as_deref() != Some(input.revision.as_str()) {
        return Err(conflict("El índice o la rama cambiaron. Revisá los cambios preparados otra vez."));
    }
    let mut command = git_command(&root);
    command.args(["-c", "gc.auto=0", "commit", "-m", message]);
    let (output, _) = run_git(command, "Git rechazó el commit. Revisá la identidad, la firma y los hooks desde la terminal.").await?;
    Ok(Json(serde_json::json!({"text": String::from_utf8_lossy(&output)})))
}
