use super::{
    editor, git_actions,
    improvement::{preview_git, task_directory},
    improvement_proposals::APPLY,
    require_live, run_git_with_input,
};
use crate::{
    Api, App, conflict,
    db::improvement::{
        ImprovementCheck, ImprovementDelivery, ImprovementProposal, ImprovementTask,
    },
    missing, unavailable,
};
use axum::{
    Json, Router,
    extract::{Path, State},
    routing::post,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    io::{Seek, Write},
    path::{Path as FilePath, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::process::Command;
use uuid::Uuid;

const GIT_FAILURE: &str =
    "Git no pudo preparar la entrega. Revisa la configuración, los permisos y la identidad de Git.";
const CHANGED: &str = "La copia debe contener solo los cambios exactos de la propuesta, sin archivos preparados ni ajenos.";
const OWNERSHIP: &str = "No se pudo verificar la copia de trabajo registrada para la tarea.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    proposal: String,
}

pub(super) fn routes() -> Router<Arc<App>> {
    Router::new().route("/workbench/improvements/{id}/delivery", post(prepare))
}

pub(super) async fn capture_application_base(app: &App, task: &ImprovementTask) -> Api<String> {
    let scratch =
        tempfile::tempdir_in(&app.project_worktrees).map_err(|_| unavailable(GIT_FAILURE))?;
    let directory = task_directory(app, &task.directory)?;
    let git = DeliveryGit {
        path: &directory,
        scratch: scratch.path(),
    };
    verify_owner(&git, task).await?;
    let task_ref = format!("refs/heads/{}", task.branch);
    if git.text(&["symbolic-ref", "HEAD"]).await? != task_ref || !git.status().await?.is_empty() {
        return Err(conflict(CHANGED));
    }
    git.tip(&task_ref).await?.ok_or_else(|| conflict(OWNERSHIP))
}

fn evidence(
    app: &App,
    task: &str,
    proposal: &str,
    base: &str,
    check: Option<&str>,
) -> Api<Option<ImprovementCheck>> {
    Ok(app
        .db
        .improvement_check(task, Some(proposal), Some(base), check)?
        .filter(|check| check.state == "passed" && check.finished_at.is_some()))
}

pub(super) fn detail(app: &App, task: &str, proposal: Option<&ImprovementProposal>) -> Api<Value> {
    let Some(proposal) = proposal.filter(|p| p.state == "applied" && p.reviewed_at.is_some())
    else {
        return Ok(Value::Null);
    };
    let Some(base) = app.db.improvement_application_base(&proposal.id)? else {
        return Ok(
            json!({"ready":false,"message":"La propuesta no se aplicó sobre un commit limpio registrado."}),
        );
    };
    let delivery = app.db.improvement_delivery(&proposal.id)?;
    let check = evidence(
        app,
        task,
        &proposal.id,
        &base,
        delivery.as_ref().map(|entry| entry.check_id.as_str()),
    )?;
    Ok(match (delivery, check) {
        (Some(entry), Some(check)) if entry.prepared => json!({"receipt":entry,"check":check}),
        (_, Some(_)) => json!({"ready":true}),
        _ => {
            json!({"ready":false,"message":"La entrega requiere una prueba aprobada de esta propuesta y su commit base. Ejecuta la prueba previa antes de aplicar, o utiliza el agente local."})
        }
    })
}

async fn prepare(
    State(app): State<Arc<App>>,
    Path(task): Path<String>,
    Json(request): Json<Request>,
) -> Api<Json<Value>> {
    require_live(&app)?;
    // Complete the receipt even when the panel disconnects after Git creates the ref.
    tokio::spawn(async move {
        let _apply = APPLY.lock().await;
        let _git = git_actions::MUTATIONS.lock().await;
        if app.improvement_runner.is_running() {
            return Err(conflict(
                "Termina las pruebas antes de preparar la entrega.",
            ));
        }
        let task = app.db.improvement_task(&task)?.ok_or_else(missing)?;
        let proposal = app
            .db
            .latest_improvement_proposal(&task.id)?
            .filter(|p| p.id == request.proposal && p.state == "applied" && p.reviewed_at.is_some())
            .ok_or_else(|| {
                conflict("Solo se puede entregar la última propuesta aprobada y aplicada.")
            })?;
        let base = app
            .db
            .improvement_application_base(&proposal.id)?
            .ok_or_else(|| {
                conflict("La propuesta no se aplicó sobre un commit limpio registrado.")
            })?;
        let branch = format!(
            "orq/entrega-{}",
            Uuid::parse_str(&proposal.id)
                .map_err(|_| conflict(OWNERSHIP))?
                .simple()
        );
        let reference = format!("refs/heads/{branch}");
        let scratch =
            tempfile::tempdir_in(&app.project_worktrees).map_err(|_| unavailable(GIT_FAILURE))?;
        let directory = task_directory(&app, &task.directory)?;
        let git = DeliveryGit {
            path: &directory,
            scratch: scratch.path(),
        };
        verify_owner(&git, &task).await?;
        let mut saved = app.db.improvement_delivery(&proposal.id)?;
        let check = evidence(
            &app,
            &task.id,
            &proposal.id,
            &base,
            saved.as_ref().map(|record| record.check_id.as_str()),
        )?
        .ok_or_else(|| {
            conflict("No hay una prueba aprobada de esta propuesta y su commit base.")
        })?;

        match (git.tip(&reference).await?, &saved) {
            (Some(tip), Some(record)) if record.branch == branch && record.commit == tip => {
                app.db.finish_improvement_delivery(&proposal.id)?;
                return Ok(Json(detail(&app, &task.id, Some(&proposal))?));
            }
            (None, None)
            | (
                None,
                Some(ImprovementDelivery {
                    prepared: false, ..
                }),
            ) => {}
            _ => {
                return Err(conflict(
                    "La rama de entrega ya existe o cambió fuera del panel.",
                ));
            }
        }

        let task_ref = format!("refs/heads/{}", task.branch);
        let tree = git.approved_tree(&base, &proposal).await?;
        git.verify_copy(&task_ref, &base, &proposal, &tree).await?;
        let commit = if let Some(record) = saved.take() {
            let expected = format!("{} {}", record.commit, base);
            if record.branch != branch
                || git
                    .text(&["rev-list", "--parents", "-n1", &record.commit])
                    .await?
                    != expected
                || git
                    .text(&["rev-parse", &format!("{}^{{tree}}", record.commit)])
                    .await?
                    != tree
            {
                return Err(conflict(
                    "La entrega pendiente no coincide con la propuesta aprobada.",
                ));
            }
            record.commit
        } else {
            let commit = git
                .text(&[
                    "-c",
                    "commit.gpgsign=false",
                    "commit-tree",
                    &tree,
                    "-p",
                    &base,
                    "-m",
                    "feat: apply approved improvement",
                    "-m",
                    &format!("Improvement proposal: {}", proposal.id),
                ])
                .await?;
            let record = ImprovementDelivery {
                branch,
                commit: commit.clone(),
                check_id: check.id,
                prepared: false,
            };
            if !app.db.reserve_improvement_delivery(&proposal.id, &record)? {
                return Err(conflict(
                    "La propuesta cambió antes de preparar la entrega.",
                ));
            }
            commit
        };
        verify_owner(&git, &task).await?;
        git.verify_copy(&task_ref, &base, &proposal, &tree).await?;
        git.create_ref(&task_ref, &base, &reference, &commit)
            .await?;
        app.db.finish_improvement_delivery(&proposal.id)?;
        Ok(Json(detail(&app, &task.id, Some(&proposal))?))
    })
    .await
    .map_err(|_| unavailable(GIT_FAILURE))?
}

struct DeliveryGit<'a> {
    path: &'a FilePath,
    scratch: &'a FilePath,
}

impl DeliveryGit<'_> {
    fn command(&self) -> Command {
        let mut git = preview_git(self.path);
        let mut hooks = std::ffi::OsString::from("core.hooksPath=");
        hooks.push(self.scratch.join("hooks"));
        git.arg("-c").arg(hooks);
        for key in [
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "GIT_NAMESPACE",
            "GIT_CONFIG",
            "GIT_CONFIG_COUNT",
            "GIT_CONFIG_PARAMETERS",
            "GIT_CONFIG_SYSTEM",
            "GIT_CONFIG_GLOBAL",
            "GIT_QUARANTINE_PATH",
            "GIT_PREFIX",
        ] {
            git.env_remove(key);
        }
        git.env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_ALLOW_PROTOCOL", "");
        git
    }

    async fn output(command: Command, input: Stdio) -> Api<Vec<u8>> {
        let (output, clipped) =
            run_git_with_input(command, GIT_FAILURE, Duration::from_secs(12), input).await?;
        if clipped {
            return Err(conflict(
                "La verificación de Git superó el límite del panel.",
            ));
        }
        Ok(output)
    }

    async fn bytes(&self, args: &[&str]) -> Api<Vec<u8>> {
        let mut git = self.command();
        git.args(args);
        Self::output(git, Stdio::null()).await
    }

    async fn text(&self, args: &[&str]) -> Api<String> {
        String::from_utf8(self.bytes(args).await?)
            .map(|text| text.trim_end_matches(['\r', '\n']).to_owned())
            .map_err(|_| conflict(OWNERSHIP))
    }

    async fn tip(&self, reference: &str) -> Api<Option<String>> {
        let row = self
            .text(&[
                "for-each-ref",
                "--format=%(refname)%00%(objectname)%00%(symref)",
                reference,
            ])
            .await?;
        if row.is_empty() {
            return Ok(None);
        }
        let parts: Vec<_> = row.split('\0').collect();
        match parts.as_slice() {
            [name, oid, ""] if *name == reference => Ok(Some((*oid).to_owned())),
            _ => Err(conflict(
                "La referencia local de entrega no es una rama directa.",
            )),
        }
    }

    async fn status(&self) -> Api<Vec<u8>> {
        // Status may invoke clean/process filters. Do not execute repository-defined commands.
        let config = self.bytes(&["config", "--null", "--list"]).await?;
        if records(&config).any(|line| line.starts_with(b"filter.")) {
            return Err(conflict(
                "La entrega del panel no admite repositorios con filtros de Git configurados.",
            ));
        }
        let index = self.bytes(&["ls-files", "-v", "--stage", "-z"]).await?;
        if records(&index)
            .any(|line| !matches!(line, [b'H', b' ', ..]) || line.starts_with(b"H 160000 "))
        {
            return Err(conflict(
                "La entrega del panel requiere un índice normal, sin submódulos ni rutas omitidas.",
            ));
        }
        self.bytes(&[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignored=matching",
            "--no-renames",
            "--ignore-submodules=none",
        ])
        .await
    }

    async fn verify_copy(
        &self,
        task_ref: &str,
        base: &str,
        proposal: &ImprovementProposal,
        tree: &str,
    ) -> Api<()> {
        if self.text(&["symbolic-ref", "HEAD"]).await? != task_ref
            || self.tip(task_ref).await?.as_deref() != Some(base)
        {
            return Err(conflict("La rama o el commit base de la copia cambió."));
        }
        let status = self.status().await?;
        let expected: HashSet<_> = proposal
            .changes
            .iter()
            .map(|change| {
                let mark = if change.revision.is_some() {
                    " M "
                } else {
                    "?? "
                };
                format!("{mark}{}", change.path).into_bytes()
            })
            .collect();
        if records(&status).collect::<HashSet<_>>() != expected.iter().map(Vec::as_slice).collect()
        {
            return Err(conflict(CHANGED));
        }
        let directory = self.path.to_str().ok_or_else(|| conflict(OWNERSHIP))?;
        for change in &proposal.changes {
            let entry = self
                .text(&["ls-tree", "-z", tree, "--", &change.path])
                .await?;
            let (fields, _) = entry.split_once('\t').ok_or_else(|| conflict(CHANGED))?;
            let fields: Vec<_> = fields.split(' ').collect();
            let [mode @ ("100644" | "100755"), "blob", object] = fields.as_slice() else {
                return Err(conflict(CHANGED));
            };
            let expected = self.bytes(&["cat-file", "blob", object]).await?;
            let path = editor::resolve(directory, &change.path)?;
            let (actual, permissions) = editor::read(&path)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if (permissions.mode() & 0o100 != 0) != (*mode == "100755") {
                    return Err(conflict(CHANGED));
                }
            }
            #[cfg(not(unix))]
            let _ = (mode, permissions);
            if actual != expected {
                return Err(conflict(CHANGED));
            }
        }
        Ok(())
    }

    async fn approved_tree(&self, base: &str, proposal: &ImprovementProposal) -> Api<String> {
        let patch = self.scratch.join("approved.patch");
        let contents = proposal
            .changes
            .iter()
            .map(|change| change.diff.as_str())
            .collect::<String>();
        std::fs::write(&patch, contents).map_err(|_| unavailable(GIT_FAILURE))?;
        let index = || {
            let mut git = self.command();
            git.env("GIT_INDEX_FILE", self.scratch.join("index")).args([
                "-c",
                "core.sparseCheckout=false",
                "-c",
                "index.sparse=false",
                "-c",
                "core.splitIndex=false",
            ]);
            git
        };
        let mut read = index();
        read.args(["read-tree", base]);
        Self::output(read, Stdio::null()).await?;
        let mut apply = index();
        apply
            .args([
                "-c",
                "apply.ignoreWhitespace=false",
                "apply",
                "--cached",
                "--unidiff-zero",
                "--whitespace=nowarn",
                "--",
            ])
            .arg(&patch);
        Self::output(apply, Stdio::null())
            .await
            .map_err(|_| conflict(CHANGED))?;
        let mut write = index();
        write.arg("write-tree");
        let tree = String::from_utf8_lossy(&Self::output(write, Stdio::null()).await?)
            .trim()
            .to_owned();
        let changed = self
            .bytes(&[
                "diff-tree",
                "-r",
                "--no-renames",
                "--name-only",
                "-z",
                base,
                &tree,
            ])
            .await?;
        let paths: HashSet<_> = proposal
            .changes
            .iter()
            .map(|change| change.path.as_bytes())
            .collect();
        if paths.len() != proposal.changes.len()
            || paths.is_empty()
            || records(&changed).collect::<HashSet<_>>() != paths
        {
            return Err(conflict(CHANGED));
        }
        Ok(tree)
    }

    async fn create_ref(
        &self,
        task_ref: &str,
        base: &str,
        reference: &str,
        commit: &str,
    ) -> Api<()> {
        let mut input =
            tempfile::tempfile_in(self.scratch).map_err(|_| unavailable(GIT_FAILURE))?;
        write!(
            input,
            "start\nverify {task_ref} {base}\ncreate {reference} {commit}\nprepare\ncommit\n"
        )
        .and_then(|_| input.rewind())
        .map_err(|_| unavailable(GIT_FAILURE))?;
        let mut git = self.command();
        git.args(["update-ref", "--no-deref", "--stdin"]);
        Self::output(git, Stdio::from(input)).await
            .map_err(|_| conflict("Git rechazó la creación de la rama. Verifica que la rama de la tarea no haya cambiado y vuelve a intentarlo."))?;
        Ok(())
    }
}

fn records(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
}

fn canonical(path: impl AsRef<FilePath>) -> Api<PathBuf> {
    path.as_ref()
        .canonicalize()
        .map_err(|_| conflict(OWNERSHIP))
}

async fn verify_owner(git: &DeliveryGit<'_>, task: &ImprovementTask) -> Api<()> {
    let registered = canonical(&task.directory)?;
    let source = canonical(&task.repository)?;
    let id = registered
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| conflict(OWNERSHIP))?;
    if id.len() != 32
        || !id.bytes().all(|byte| byte.is_ascii_hexdigit())
        || task.branch != format!("orq/mejora-{}", &id[..12])
        || registered == source
        || registered != git.path
    {
        return Err(conflict(OWNERSHIP));
    }
    let common = canonical(
        git.text(&["rev-parse", "--path-format=absolute", "--git-common-dir"])
            .await?,
    )?;
    let private = canonical(git.text(&["rev-parse", "--absolute-git-dir"]).await?)?;
    let source_git = DeliveryGit {
        path: &source,
        scratch: git.scratch,
    };
    let source_common = canonical(
        source_git
            .text(&["rev-parse", "--path-format=absolute", "--git-common-dir"])
            .await?,
    )?;
    let back = std::fs::read_to_string(private.join("gitdir")).map_err(|_| conflict(OWNERSHIP))?;
    if canonical(git.text(&["rev-parse", "--show-toplevel"]).await?)? != registered
        || canonical(source_git.text(&["rev-parse", "--show-toplevel"]).await?)? != source
        || common != source_common
        || private.parent() != Some(common.join("worktrees").as_path())
        || canonical(back.trim_end_matches(['\r', '\n']))? != registered.join(".git")
    {
        return Err(conflict(OWNERSHIP));
    }
    for marker in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-apply",
        "rebase-merge",
        "sequencer",
        "BISECT_START",
    ] {
        if private
            .join(marker)
            .try_exists()
            .map_err(|_| conflict(OWNERSHIP))?
        {
            return Err(conflict(
                "Termina la operación de Git abierta en la copia antes de preparar la entrega.",
            ));
        }
    }
    Ok(())
}
