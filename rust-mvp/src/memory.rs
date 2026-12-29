use crate::{
    Api, ApiError, App, bad,
    db::memory::{Hit, Observation, Summary},
    missing,
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{get, post},
};
use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    sync::{Arc, LazyLock},
};

static ASSIGNMENTS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r#"(?ix)\b((?:[a-z0-9]+_)*(?:password|passwd|contraseña|secret|secreto|api[_\x20-]?key|secret[_\x20-]?key|access[_\x20-]?key|client[_\x20-]?secret|access[_\x20-]?token|refresh[_\x20-]?token|token)\s*[:=]\s*)(?:"[^"\r\n]*"|'[^'\r\n]*'|[^\s,;]+)"#
).unwrap()
});

static CREDENTIALS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?s:-----BEGIN [A-Z ]*PRIVATE KEY-----.*?(?:-----END [A-Z ]*PRIVATE KEY-----|\z))|(?i:\bBearer\s+[A-Za-z0-9._~+/\-=]{8,})|\b(?:sk-[A-Za-z0-9_-]{12,}|gh[pousr]_[A-Za-z0-9_]{12,}|github_pat_[A-Za-z0-9_]{12,}|AKIA[A-Z0-9]{16}|eyJ[A-Za-z0-9_-]{6,}\.[A-Za-z0-9_-]{6,}\.[A-Za-z0-9_-]{8,})"
).unwrap()
});

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Decision,
    Fact,
    Bug,
    Preference,
    Handoff,
}

impl Kind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Decision => "decision",
            Self::Fact => "fact",
            Self::Bug => "bug",
            Self::Preference => "preference",
            Self::Handoff => "handoff",
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    kind: Kind,
    title: String,
    content: String,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Serialize)]
pub struct Sanitized {
    pub kind: Kind,
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
    pub redactions: usize,
}

impl Input {
    fn sanitize(self) -> Api<Sanitized> {
        let title = self.title.trim();
        let content = self.content.trim();
        if title.is_empty() || title.len() > 200 || content.is_empty() || content.len() > 8000 {
            return Err(bad(
                "Indicá un título de hasta 200 bytes y una observación de hasta 8.000 bytes.",
            ));
        }
        if self.tags.len() > 12 || self.tags.iter().any(|tag| tag.len() > 80) {
            return Err(bad("Usá hasta doce etiquetas de 80 bytes cada una."));
        }
        let mut redactions = 0;
        let title = redact(title, &mut redactions);
        let content = redact(content, &mut redactions);
        let tags = self
            .tags
            .iter()
            .map(|tag| tag.trim())
            .filter(|tag| !tag.is_empty())
            .map(|tag| redact(tag, &mut redactions))
            .collect();
        Ok(Sanitized {
            kind: self.kind,
            title,
            content,
            tags,
            redactions,
        })
    }
}

pub(crate) fn redact(text: &str, count: &mut usize) -> String {
    // Remove standalone credentials and multiline keys before replacing single-line assignments.
    let text = CREDENTIALS.replace_all(text, |_: &Captures<'_>| {
        *count += 1;
        "[REDACTADO]"
    });
    ASSIGNMENTS
        .replace_all(&text, |capture: &Captures<'_>| {
            if capture
                .get(0)
                .is_none_or(|part| !part.as_str().ends_with("[REDACTADO]"))
            {
                *count += 1;
            }
            format!("{}[REDACTADO]", &capture[1])
        })
        .into_owned()
}

pub(crate) fn terms(text: &str) -> Option<String> {
    const COMMON: &[&str] = &[
        "para", "desde", "sobre", "entre", "como", "todo", "toda", "este", "esta", "cual",
        "cuales", "será", "donde", "debe", "dentro", "anterior", "agregá", "incluí", "prepará",
        "redactá",
    ];
    let mut unique = HashSet::new();
    let tokens: Vec<_> = text
        .split(|char: char| !char.is_alphanumeric())
        .filter(|token| token.chars().count() >= 3)
        .map(str::to_lowercase)
        .filter(|token| !COMMON.contains(&token.as_str()) && unique.insert(token.clone()))
        .take(16)
        .map(|token| format!("\"{}\"", token.chars().take(64).collect::<String>()))
        .collect();
    (!tokens.is_empty()).then(|| tokens.join(" OR "))
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route(
            "/sessions/{id}/summary",
            get(session_summary)
                .post(save_summary)
                .delete(remove_summary),
        )
        .route("/sessions/{id}/summary/preview", post(preview_summary))
        .route("/projects/{id}/memory", get(search).post(create))
        .route("/projects/{id}/memory/preview", post(preview))
        .route(
            "/projects/{id}/memory/{observation}",
            get(detail).post(edit).delete(remove),
        )
}

fn require_project(app: &App, id: &str) -> Api<()> {
    if !app.db.project_exists(id)? {
        return Err(missing());
    }
    Ok(())
}

fn require_chat(app: &App, id: &str) -> Api<()> {
    if !app.db.exists(id)? {
        return Err(missing());
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SummaryInput {
    project: String,
    title: String,
    content: String,
}

impl SummaryInput {
    fn sanitize(self, app: &App, session: &str) -> Api<(String, Sanitized)> {
        require_chat(app, session)?;
        require_project(app, &self.project)?;
        if app
            .db
            .chat_project_id(session)?
            .is_some_and(|bound| bound != self.project)
        {
            return Err(bad(
                "El resumen debe guardarse en el proyecto de la conversación.",
            ));
        }
        let item = Input {
            kind: Kind::Handoff,
            title: self.title,
            content: self.content,
            tags: vec![],
        };
        Ok((self.project, item.sanitize()?))
    }
}

async fn session_summary(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> Api<Json<Option<Summary>>> {
    require_chat(&app, &id)?;
    Ok(Json(app.db.summary(&id)?))
}

async fn preview_summary(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(input): Json<SummaryInput>,
) -> Api<Json<Sanitized>> {
    Ok(Json(input.sanitize(&app, &id)?.1))
}

async fn save_summary(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(input): Json<SummaryInput>,
) -> Api<Json<Summary>> {
    let (project, item) = input.sanitize(&app, &id)?;
    Ok(Json(app.db.save_summary(
        &id,
        Summary {
            project,
            title: item.title,
            content: item.content,
        },
    )?))
}

async fn remove_summary(State(app): State<Arc<App>>, Path(id): Path<String>) -> Api<Json<Value>> {
    require_chat(&app, &id)?;
    app.db.remove_summary(&id)?;
    Ok(Json(json!({"removed":true})))
}

#[derive(Deserialize)]
struct Search {
    q: Option<String>,
}

async fn search(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<Search>,
) -> Api<Json<Vec<Hit>>> {
    require_project(&app, &id)?;
    let query = query.q.as_deref().unwrap_or_default().trim();
    if query.len() > 240 {
        return Err(bad("La búsqueda admite hasta 240 bytes."));
    }
    let hits = if query.is_empty() {
        app.db.recent_memory(&id)?
    } else if let Some(expr) = terms(query) {
        app.db.search_memory(&id, &expr, 20)?
    } else {
        vec![]
    };
    Ok(Json(hits))
}

async fn preview(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(input): Json<Input>,
) -> Api<Json<Sanitized>> {
    require_project(&app, &id)?;
    Ok(Json(input.sanitize()?))
}

async fn create(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(input): Json<Input>,
) -> Api<(StatusCode, Json<Observation>)> {
    require_project(&app, &id)?;
    Ok((
        StatusCode::CREATED,
        Json(app.db.add_memory(&id, input.sanitize()?)?),
    ))
}

async fn detail(
    State(app): State<Arc<App>>,
    Path((id, observation)): Path<(String, String)>,
) -> Api<Json<Observation>> {
    Ok(Json(app.db.memory(&id, &observation)?.ok_or_else(missing)?))
}

async fn edit(
    State(app): State<Arc<App>>,
    Path((id, observation)): Path<(String, String)>,
    Json(input): Json<Input>,
) -> Api<Json<Observation>> {
    Ok(Json(
        app.db
            .edit_memory(&id, &observation, input.sanitize()?)?
            .ok_or_else(missing)?,
    ))
}

async fn remove(
    State(app): State<Arc<App>>,
    Path((id, observation)): Path<(String, String)>,
) -> Api<Json<Value>> {
    if !app.db.remove_memory(&id, &observation)? {
        return Err(ApiError(
            StatusCode::NOT_FOUND,
            "No se encontró la observación en este proyecto.",
        ));
    }
    Ok(Json(json!({"removed":true})))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redacts_assignments_tokens_and_private_key_blocks() {
        let value = "contraseña: prueba-secreta\nBearer abc12345\nsk-1234567890abcde\n-----BEGIN PRIVATE KEY-----\nsecret-body\n-----END PRIVATE KEY-----";
        let mut count = 0;
        let cleaned = redact(value, &mut count);
        assert_eq!(count, 4);
        assert_eq!(
            cleaned,
            "contraseña: [REDACTADO]\n[REDACTADO]\n[REDACTADO]\n[REDACTADO]"
        );
    }

    #[test]
    fn keeps_fts_query_as_terms() {
        assert_eq!(
            terms("acceso* OR (servidor) servidor NOT abril"),
            Some("\"acceso\" OR \"servidor\" OR \"not\" OR \"abril\"".into())
        );
    }
}
