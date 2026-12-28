use super::{
    editor, git_command, git_output,
    improvement::task_directory,
    improvement_proposals::{MAX_CONTEXT_BYTES, MAX_FILE_BYTES, MAX_FILES, verify_branch},
    require_live,
};
use crate::{Api, App, bad, missing, servers::workspace::assistant_path};
use axum::{
    Json,
    extract::{Path, State},
};
use serde::Serialize;
use std::{collections::HashSet, sync::Arc};

const MAX_SCAN_FILES: usize = 600;
const MAX_TERMS: usize = 24;

#[derive(Serialize)]
pub(super) struct Suggestions {
    files: Vec<Suggestion>,
    limited: bool,
}

#[derive(Serialize)]
struct Suggestion {
    path: String,
    path_terms: Vec<String>,
    content_terms: Vec<String>,
}

pub(super) async fn suggest(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> Api<Json<Suggestions>> {
    require_live(&app)?;
    let task = app.db.improvement_task(&id)?.ok_or_else(missing)?;
    let directory = task_directory(&app, &task.directory)?;
    verify_branch(&task).await?;
    let terms = search_terms(&task.objective, &task.acceptance);
    if terms.is_empty() {
        return Err(bad(
            "Agregá nombres de archivos, funciones o términos concretos al objetivo.",
        ));
    }

    let mut git = git_command(std::path::Path::new(&task.directory));
    git.env_remove("GIT_DIR")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .args(["ls-files", "--cached", "--deduplicate", "-z"]);
    let (paths, limited) = git_output(git).await?;
    let directory = directory
        .into_os_string()
        .into_string()
        .map_err(|_| bad("La ruta de la copia no es UTF-8."))?;
    let result = editor::blocking(move || Ok(scan(&directory, &paths, &terms, limited))).await?;
    Ok(Json(result))
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
}

fn search_terms(objective: &str, acceptance: &str) -> Vec<(String, usize)> {
    let mut seen = HashSet::new();
    let mut terms = Vec::new();
    // Remove common task wording so that file and symbol names can rank first.
    let common = [
        "agregar",
        "añadir",
        "arreglar",
        "cambiar",
        "cambio",
        "comprobar",
        "corregir",
        "cuando",
        "debe",
        "debería",
        "después",
        "desde",
        "donde",
        "editar",
        "entre",
        "error",
        "estas",
        "este",
        "archivo",
        "archivos",
        "funciona",
        "funcionar",
        "hace",
        "hacer",
        "mejorar",
        "mostrar",
        "nuevo",
        "nueva",
        "para",
        "pasa",
        "permitir",
        "prueba",
        "pruebas",
        "puede",
        "resultado",
        "sobre",
        "tarea",
        "tiene",
        "todo",
        "usar",
        "verificar",
        "with",
        "that",
        "should",
        "from",
        "when",
        "after",
        "test",
        "tests",
        "file",
        "files",
    ];
    for (text, weight) in [(objective, 2), (acceptance, 1)] {
        let normalized = text.to_lowercase();
        for word in words(&normalized) {
            if word.chars().count() < 3 || word.len() > 48 || common.contains(&word) {
                continue;
            }
            if seen.insert(word.to_owned()) {
                terms.push((word.to_owned(), weight));
                if terms.len() == MAX_TERMS {
                    return terms;
                }
            }
        }
    }
    terms
}

fn matches(terms: &[(String, usize)], text: &str) -> (usize, Vec<String>) {
    let normalized = text.to_lowercase();
    let present: HashSet<&str> = words(&normalized).collect();
    let mut score = 0;
    let matched = terms
        .iter()
        .filter_map(|(term, weight)| {
            if present.contains(term.as_str()) {
                score += weight;
                Some(term.clone())
            } else {
                None
            }
        })
        .collect();
    (score, matched)
}

fn scan(
    directory: &str,
    entries: &[u8],
    terms: &[(String, usize)],
    truncated: bool,
) -> Suggestions {
    let mut paths: Vec<_> = entries
        .split_inclusive(|byte| *byte == 0)
        .filter_map(|entry| std::str::from_utf8(entry.strip_suffix(&[0])?).ok())
        .filter(|path| assistant_path(path))
        .filter(|path| {
            !matches!(
                path.rsplit('/').next(),
                Some("Cargo.lock" | "package-lock.json" | "pnpm-lock.yaml" | "yarn.lock")
            )
        })
        .map(|path| {
            let (score, path_terms) = matches(terms, path);
            (score, path, path_terms)
        })
        .collect();
    paths.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
    let limited = truncated || paths.len() > MAX_SCAN_FILES;
    let mut candidates = Vec::new();
    let mut resolved = HashSet::new();
    for (path_score, name, path_terms) in paths.into_iter().take(MAX_SCAN_FILES) {
        let Ok(path) = editor::resolve(directory, name) else {
            continue;
        };
        if !resolved.insert(path.clone()) {
            continue;
        }
        if !std::fs::metadata(&path)
            .is_ok_and(|info| info.is_file() && info.len() <= MAX_FILE_BYTES as u64)
        {
            continue;
        }
        let Ok((bytes, permissions)) = editor::read(&path) else {
            continue;
        };
        if bytes.len() > MAX_FILE_BYTES {
            continue;
        }
        let Ok(document) = editor::document(&bytes, &permissions) else {
            continue;
        };
        if !document.writable {
            continue;
        }
        let (content_score, content_terms) = matches(terms, &document.text);
        let score = path_score * 4 + content_score;
        if score > 0 {
            candidates.push((
                score,
                bytes.len(),
                Suggestion {
                    path: name.to_owned(),
                    path_terms,
                    content_terms,
                },
            ));
        }
    }
    candidates.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.2.path.cmp(&b.2.path)));
    let mut remaining = MAX_CONTEXT_BYTES;
    let files = candidates
        .into_iter()
        .filter_map(|(_, size, file)| {
            if size > remaining {
                return None;
            }
            remaining -= size;
            Some(file)
        })
        .take(MAX_FILES)
        .collect();
    Suggestions { files, limited }
}
