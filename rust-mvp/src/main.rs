mod chat_images;
mod db;
mod memory;
mod opencode;
mod planning;
mod profile;
mod projects;
mod servers;
mod web_login;
mod workbench;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path as RoutePath, Query, Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{
        Html, IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
    routing::{get, post},
};
use clap::Parser;
use db::Db;
use opencode::OpenCode;
use orquestrator_rust::local::{data_path, open_url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    convert::Infallible,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::{
    net::TcpListener,
    process::{Child, Command},
    time,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Parser)]
#[command(about = "Orquestrator Rust: chat y ejecuciones locales")]
struct Args {
    #[arg(long)]
    demo: bool,
    #[arg(long, default_value_t = 3300)]
    port: u16,
    #[arg(long)]
    data: Option<PathBuf>,
    #[arg(long, env = "ORQUESTOR_OPENCODE_URL", conflicts_with = "opencode_bin")]
    opencode_url: Option<String>,
    #[arg(long)]
    opencode_bin: Option<PathBuf>,
    #[arg(long, conflicts_with_all = ["demo", "opencode_url", "openai_api_key_file"])]
    codex_backup: bool,
    #[arg(long, env = "ORQUESTOR_CODEX_ACCOUNTS", value_parser = clap::value_parser!(u8).range(1..=8),
          conflicts_with_all = ["demo", "opencode_url", "openai_api_key_file"])]
    codex_accounts: Option<u8>,
    #[arg(long, conflicts_with_all = ["demo", "opencode_url"])]
    openai_api_key_file: Option<PathBuf>,
    #[arg(long)]
    no_browser: bool,
    #[arg(long)]
    web_setup: bool,
    #[arg(long, env = "ORQUESTOR_PROFILE")]
    profile: Option<PathBuf>,
}

#[derive(Clone)]
enum Provider {
    Demo,
    Codex(OpenCode),
}

#[derive(Clone, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum Link {
    Idle,
    Starting,
    Waiting { url: &'static str, code: String },
    Authorized,
    Failed { message: &'static str },
}

impl Link {
    fn pending(&self) -> bool {
        matches!(self, Self::Starting | Self::Waiting { .. })
    }
}

const MAX_ACTIVE_RUNS: usize = 4;

struct Control {
    active: HashMap<String, CancellationToken>,
    link: Link,
    link_account: usize,
}

struct App {
    db: Db,
    provider: Provider,
    api_mode: bool,
    profile: profile::Profile,
    owner: String,
    web_login: web_login::WebLogin,
    parent_token: Option<String>,
    update_dir: PathBuf,
    control: Mutex<Control>,
    server_tests: servers::ServerTests,
    workspace_proposals: servers::WorkspaceProposals,
    project_worktrees: PathBuf,
    improvement_runner: workbench::ImprovementRunner,
    terminals: workbench::Terminals,
    shutdown: CancellationToken,
}

impl App {
    fn selected_model(&self) -> db::Result<Option<String>> {
        match &self.provider {
            Provider::Demo => Ok(Some("demo".to_owned())),
            Provider::Codex(_) => self.db.model(),
        }
    }
}

impl Control {
    fn check_run_capacity(&self) -> Api<()> {
        if self.link.pending() {
            return Err(conflict(
                "Terminá la vinculación con Codex antes de iniciar una ejecución.",
            ));
        }
        if self.active.len() >= MAX_ACTIVE_RUNS {
            return Err(conflict("Ya hay cuatro ejecuciones en curso."));
        }
        Ok(())
    }
}

#[derive(Debug)]
struct ApiError(StatusCode, &'static str);
type Api<T> = Result<T, ApiError>;

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

impl From<rusqlite::Error> for ApiError {
    fn from(error: rusqlite::Error) -> Self {
        eprintln!("SQLite: {error}");
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "No se pudo acceder al historial local.",
        )
    }
}

fn bad(message: &'static str) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, message)
}
fn missing() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "No se encontró el recurso.")
}
fn conflict(message: &'static str) -> ApiError {
    ApiError(StatusCode::CONFLICT, message)
}
fn unavailable(message: &'static str) -> ApiError {
    ApiError(StatusCode::BAD_GATEWAY, message)
}

async fn auth(State(app): State<Arc<App>>, req: Request, next: Next) -> Response {
    let provided = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .unwrap_or_default();
    let mut response = if bool::from(provided.as_bytes().ct_eq(app.owner.as_bytes()))
        || app.web_login.authenticated(req.headers())
    {
        next.run(req).await
    } else {
        ApiError(
            StatusCode::UNAUTHORIZED,
            "Iniciá sesión para abrir el panel.",
        )
        .into_response()
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn settings(State(app): State<Arc<App>>) -> Api<Json<Value>> {
    let selected = app.db.model()?;
    match &app.provider {
        Provider::Demo => Ok(Json(
            json!({"demo":true,"selected":"demo","models":[],"link":Link::Idle}),
        )),
        Provider::Codex(client) => {
            let result = client.models().await;
            let (connected, models, diagnostic) = match result {
                Ok((connected, models)) => (connected, models, None),
                Err(message) => (false, vec![], Some(message)),
            };
            let accounts = futures_util::future::join_all(client.backups().iter().enumerate().map(
                |(index, backup)| async move {
                    let connected = backup.models().await.is_ok_and(|(connected, _)| connected);
                    json!({"id":index + 1,"connected":connected,"quota_wait":backup.quota_wait()})
                },
            ))
            .await;
            let (link, link_account) = {
                let control = app.control.lock().unwrap();
                (control.link.clone(), control.link_account)
            };
            let backup = accounts.first().map(|entry| json!({
                "connected":entry["connected"], "active":entry["connected"] == true && client.quota_wait()
            }));
            let usable = selected
                .as_deref()
                .filter(|id| models.iter().any(|m| m.id == *id));
            Ok(Json(
                json!({"demo":false,"selected":usable,"connected":connected,"models":models,"link":link,"link_backup":link_account > 0,"link_account":link_account,"accounts":accounts,"backup":backup,"diagnostic":diagnostic,"api_mode":app.api_mode}),
            ))
        }
    }
}

async fn link_status(State(app): State<Arc<App>>) -> Json<Link> {
    Json(app.control.lock().unwrap().link.clone())
}

async fn start_link(State(app): State<Arc<App>>) -> Api<Json<Link>> {
    start_account_link(app, 0).await
}

async fn start_backup_link(State(app): State<Arc<App>>) -> Api<Json<Link>> {
    start_account_link(app, 1).await
}

async fn start_numbered_link(
    State(app): State<Arc<App>>,
    RoutePath(account): RoutePath<usize>,
) -> Api<Json<Link>> {
    start_account_link(app, account).await
}

async fn start_account_link(app: Arc<App>, account: usize) -> Api<Json<Link>> {
    let Provider::Codex(primary) = &app.provider else {
        return Err(bad("Codex está deshabilitado en la demo."));
    };
    if app.api_mode {
        return Err(bad("Este motor usa una clave de la API de OpenAI."));
    }
    let target = if account == 0 {
        primary
    } else {
        primary
            .backups()
            .get(account - 1)
            .map(Arc::as_ref)
            .ok_or_else(|| bad("Esa cuenta no está configurada en el motor."))?
    }
    .clone();
    {
        let mut control = app.control.lock().unwrap();
        if control.link.pending() {
            if control.link_account != account {
                return Err(conflict("Terminá la vinculación que ya está en curso."));
            }
            return Ok(Json(control.link.clone()));
        }
        if !control.active.is_empty() || app.workspace_proposals.has_active_requests() {
            return Err(conflict(
                "Esperá a que terminen las ejecuciones y propuestas antes de vincular o cambiar de cuenta.",
            ));
        }
        control.link = Link::Starting;
        control.link_account = account;
    }
    tokio::spawn(async move {
        let result = tokio::select! {
            _ = app.shutdown.cancelled() => return,
            result = async {
                let (method, code) = target.device_code().await?;
                app.control.lock().unwrap().link = Link::Waiting {url: opencode::DEVICE_URL, code};
                target.authorize(method).await?;
                target.reset_quota();
                Ok(())
            } => result,
        };
        app.control.lock().unwrap().link = match result {
            Ok(()) => Link::Authorized,
            Err(message) => Link::Failed { message },
        };
    });
    Ok(Json(Link::Starting))
}

#[derive(Deserialize)]
struct Selection {
    model: String,
}

async fn select_model(
    State(app): State<Arc<App>>,
    Json(body): Json<Selection>,
) -> Api<Json<Value>> {
    validate_model(&app, &body.model).await?;
    app.db.select(&body.model)?;
    Ok(Json(json!({"selected":body.model})))
}

async fn validate_model(app: &App, model: &str) -> Api<()> {
    let Provider::Codex(client) = &app.provider else {
        return Err(bad("La demo usa un modelo simulado."));
    };
    let (_, catalog) = client.models().await.map_err(unavailable)?;
    if !catalog.iter().any(|entry| entry.id == model) {
        return Err(bad("Selecciona un modelo del catálogo conectado."));
    }
    Ok(())
}

async fn chat_model(
    State(app): State<Arc<App>>,
    RoutePath(session): RoutePath<String>,
) -> Api<Json<Value>> {
    if !app.db.exists(&session)? {
        return Err(missing());
    }
    Ok(Json(json!({"selected":app.db.chat_model(&session)?})))
}

async fn select_chat_model(
    State(app): State<Arc<App>>,
    RoutePath(session): RoutePath<String>,
    Json(body): Json<Selection>,
) -> Api<Json<Value>> {
    if !app.db.exists(&session)? {
        return Err(missing());
    }
    validate_model(&app, &body.model).await?;
    app.db.select_chat_model(&session, &body.model)?;
    Ok(Json(json!({"selected":body.model})))
}

async fn sessions(State(app): State<Arc<App>>) -> Api<Json<Vec<db::ChatActivity>>> {
    Ok(Json(app.db.list()?))
}

#[derive(Deserialize)]
struct NewSession {
    title: String,
    server_id: Option<String>,
    project_id: Option<String>,
    directory: Option<String>,
}

async fn create(
    State(app): State<Arc<App>>,
    Json(body): Json<NewSession>,
) -> Api<Json<db::Session>> {
    let title = body.title.trim();
    if title.is_empty() || title.chars().count() > 120 {
        return Err(bad("Escribí un nombre de hasta 120 caracteres."));
    }
    let directory = match body.directory {
        Some(path) if body.server_id.is_some() => Some(workbench::remote_folder(&path)?),
        Some(path) => Some(workbench::canonical_chat_folder(path).await?),
        None => None,
    };
    Ok(Json(
        app.db
            .create(title.to_owned(), body.server_id, body.project_id, directory)?
            .ok_or_else(missing)?,
    ))
}

async fn chat_context(
    State(app): State<Arc<App>>,
    RoutePath(session): RoutePath<String>,
) -> Api<Json<Option<db::memory::ChatContext>>> {
    if !app.db.exists(&session)? {
        return Err(missing());
    }
    Ok(Json(app.db.chat_context(&session)?))
}

async fn history(
    State(app): State<Arc<App>>,
    RoutePath(session): RoutePath<String>,
) -> Api<Json<Vec<db::Run>>> {
    if !app.db.exists(&session)? {
        return Err(missing());
    }
    Ok(Json(app.db.history(&session)?))
}

#[derive(Deserialize)]
struct Prompt {
    prompt: String,
    #[serde(default)]
    images: Vec<chat_images::ImageInput>,
}

async fn start_run(
    State(app): State<Arc<App>>,
    RoutePath(session): RoutePath<String>,
    Json(body): Json<Prompt>,
) -> Api<Json<Value>> {
    let prompt = body.prompt.trim();
    if prompt.len() > 12_000 || (prompt.is_empty() && body.images.is_empty()) {
        return Err(bad(
            "Escribí un mensaje de hasta 12.000 bytes o adjuntá una imagen.",
        ));
    }
    let images = chat_images::validate(body.images)?;
    if !app.db.exists(&session)? {
        return Err(missing());
    }
    let model = match &app.provider {
        Provider::Demo => Some("demo".to_owned()),
        Provider::Codex(_) => match app.db.chat_model(&session)? {
            Some(model) => Some(model),
            None => app.selected_model()?,
        },
    }
    .ok_or_else(|| bad("Selecciona un modelo disponible antes de enviar el mensaje."))?;
    if !images.is_empty()
        && let Provider::Codex(client) = &app.provider
    {
        let (_, models) = client.models().await.map_err(unavailable)?;
        if !models
            .iter()
            .any(|entry| entry.id == model && entry.accepts_images)
        {
            return Err(bad("Selecciona un modelo que acepte imágenes."));
        }
    }
    let id = Uuid::new_v4().to_string();
    let cancellation = app.shutdown.child_token();
    let (past, context) = {
        let mut control = app.control.lock().unwrap();
        control.check_run_capacity()?;
        let past = app.db.history(&session)?;
        let context = app.db.chat_context(&session)?;
        if let Err(error) = app.db.start(&id, &session, prompt, &model, &images) {
            if error.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) {
                return Err(conflict(
                    "Ya hay una respuesta en curso en esta conversación.",
                ));
            }
            return Err(error.into());
        }
        control.active.insert(id.clone(), cancellation.clone());
        (past, context)
    };
    let mut response = json!({"run":id});
    if let Some(context) = &context {
        response["project_context"] = json!(context);
    }
    tokio::spawn(run(
        app,
        id.clone(),
        model,
        prompt.to_owned(),
        RunKind::Chat {
            past,
            images,
            context,
        },
        cancellation,
    ));
    Ok(Json(response))
}

enum RunKind {
    Chat {
        past: Vec<db::Run>,
        images: Vec<chat_images::Image>,
        context: Option<db::memory::ChatContext>,
    },
    Task(String),
    Plan(db::drafts::DraftRequest),
}

async fn run(
    app: Arc<App>,
    id: String,
    model: String,
    prompt: String,
    kind: RunKind,
    cancellation: CancellationToken,
) {
    let result = match &app.provider {
        Provider::Demo => {
            let example;
            let proposal;
            let chunks = match &kind {
                RunKind::Chat { images, .. } if !images.is_empty() => [
                    "Recibí las imágenes de prueba. La demo no analiza su contenido. ",
                    "",
                    &prompt,
                ],
                RunKind::Chat { .. } => [
                    "Este es un chat de demostración. ",
                    "Tu mensaje fue: ",
                    &prompt,
                ],
                RunKind::Plan(_) => {
                    proposal = planning::demo_plan();
                    ["", "", &proposal]
                }
                RunKind::Task(key) => {
                    example = format!("La tarea «{key}» terminó.");
                    [
                        "Entrega simulada. ",
                        &example,
                        " Revisá el resultado para continuar con el plan.",
                    ]
                }
            };
            let mut output = String::new();
            for chunk in chunks {
                tokio::select! {
                    _ = cancellation.cancelled() => break,
                    _ = time::sleep(Duration::from_millis(280)) => {}
                }
                if !matches!(&kind, RunKind::Plan(_)) && app.db.delta(&id, chunk).is_err() {
                    break;
                }
                output.push_str(chunk);
            }
            Ok(output)
        }
        Provider::Codex(client) => {
            let (past, images, context) = match &kind {
                RunKind::Chat {
                    past,
                    images,
                    context,
                } => (past.as_slice(), images.as_slice(), context.as_ref()),
                RunKind::Task(_) | RunKind::Plan(_) => (&[][..], &[][..], None),
            };
            let mut used = prompt.len();
            let mut messages = Vec::new();
            if let Some(context) = context.filter(|context| context.summary.is_some()) {
                // This is reference data, not a prior turn or a system instruction.
                let reference = json!({"project_context":context});
                used += reference.to_string().len();
                messages.push(reference);
            }
            let mut memory = Vec::new();
            for turn in past
                .iter()
                .rev()
                .filter(|turn| turn.state == "completed")
                .take(8)
            {
                used += turn.prompt.len() + turn.answer.len();
                if used > 30_000 {
                    break;
                }
                memory.push((turn.prompt.as_str(), turn.answer.as_str()));
            }
            for (user, assistant) in memory.into_iter().rev() {
                messages.push(json!({"role":"user","content":user}));
                messages.push(json!({"role":"assistant","content":assistant}));
            }
            messages.push(json!({"role":"user","content":if prompt.is_empty() {
                "Describí la imagen o las imágenes adjuntas."
            } else { &prompt }}));
            client
                .complete(&model, &messages, images, cancellation.clone(), |part| {
                    matches!(&kind, RunKind::Plan(_)) || app.db.delta(&id, part).is_ok()
                })
                .await
        }
    };
    let result = match &kind {
        RunKind::Plan(objective) if !cancellation.is_cancelled() => {
            result.and_then(|reply| planning::normalize(objective, &reply))
        }
        _ => result,
    };
    let mut control = app.control.lock().unwrap();
    let final_state = if cancellation.is_cancelled() {
        app.db
            .finish(&id, "cancelled", Some("Ejecución cancelada."))
    } else {
        match result {
            Ok(text) if !text.is_empty() => app.db.finish(&id, "completed", Some(&text)),
            Ok(_) => app
                .db
                .finish(&id, "failed", Some("No se pudo generar una respuesta.")),
            Err(message) => app.db.finish(&id, "failed", Some(message)),
        }
    };
    if let Err(error) = final_state {
        eprintln!("No se pudo cerrar la ejecución: {error}");
    }
    control.active.remove(&id);
}

async fn run_profile(
    State(app): State<Arc<App>>,
    RoutePath(id): RoutePath<String>,
) -> Api<Json<Option<db::memory::ProfileSnapshot>>> {
    app.db.run(&id)?.ok_or_else(missing)?;
    Ok(Json(app.db.profile_snapshot(&id)?))
}

async fn get_run(
    State(app): State<Arc<App>>,
    RoutePath(id): RoutePath<String>,
) -> Api<Json<db::Run>> {
    Ok(Json(app.db.run(&id)?.ok_or_else(missing)?))
}

async fn cancel(State(app): State<Arc<App>>, RoutePath(id): RoutePath<String>) -> Api<Json<Value>> {
    let control = app.control.lock().unwrap();
    let run = app.db.run(&id)?.ok_or_else(missing)?;
    if let Some(active) = control.active.get(&id) {
        active.cancel();
    }
    Ok(Json(json!({"state":run.state})))
}

#[derive(Deserialize)]
struct Cursor {
    #[serde(default)]
    after: i64,
}

async fn events(
    State(app): State<Arc<App>>,
    RoutePath(id): RoutePath<String>,
    Query(cursor): Query<Cursor>,
) -> Api<Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>>> {
    app.db.run(&id)?.ok_or_else(missing)?;
    let stream = async_stream::stream! {
        let mut after = cursor.after.max(0);
        loop {
            let Ok(batch) = app.db.events(&id, after) else {break;};
            let full = batch.len() == 128;
            for record in batch {
                after = record.seq;
                yield Ok(Event::default().id(after.to_string()).json_data(&record).expect("evento JSON"));
            }
            if !full {
                match app.db.run(&id) {
                    Ok(Some(run)) if run.state == "running" => {}
                    _ => {
                        // A run can finish between the event query and the state query.
                        if app.db.events(&id, after).is_ok_and(|events| !events.is_empty()) { continue; }
                        break;
                    }
                }
                tokio::select! {
                    _ = app.shutdown.cancelled() => break,
                    _ = time::sleep(Duration::from_millis(150)) => {}
                }
            }
        }
    };
    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

async fn interface(State(app): State<Arc<App>>) -> Json<Value> {
    Json(json!({"engine":"orquestrator-rust","demo":matches!(app.provider, Provider::Demo)}))
}

#[derive(Deserialize)]
struct Close {
    nonce: String,
}

async fn close_local(State(app): State<Arc<App>>, Json(body): Json<Close>) -> Api<Json<Value>> {
    let token = app.parent_token.as_ref().ok_or_else(missing)?;
    if !bool::from(token.as_bytes().ct_eq(body.nonce.as_bytes())) {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "El cliente no inició este daemon.",
        ));
    }
    app.shutdown.cancel();
    Ok(Json(json!({"closing":true})))
}

async fn desktop_config(
    State(app): State<Arc<App>>,
) -> Api<Json<Option<orquestrator_rust::update_config::Config>>> {
    let config = orquestrator_rust::update_config::Config::read(&app.update_dir).map_err(|_| {
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "No se pudo leer la configuración local.",
        )
    })?;
    Ok(Json(config))
}

async fn save_desktop_config(
    State(app): State<Arc<App>>,
    Json(config): Json<orquestrator_rust::update_config::Config>,
) -> Api<Json<Value>> {
    config.validate().map_err(bad)?;
    config.save(&app.update_dir).map_err(|_| {
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "No se pudo guardar la configuración local.",
        )
    })?;
    Ok(Json(json!({"saved":true})))
}

async fn clear_desktop_config(State(app): State<Arc<App>>) -> Api<Json<Value>> {
    orquestrator_rust::update_config::Config::clear(&app.update_dir).map_err(|_| {
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "No se pudo quitar la configuración local.",
        )
    })?;
    Ok(Json(json!({"cleared":true})))
}

fn router(app: Arc<App>) -> Router {
    let api = Router::new()
        .merge(projects::routes())
        .merge(planning::routes())
        .merge(memory::routes())
        .merge(servers::routes())
        .merge(workbench::routes())
        .route("/interface", get(interface))
        .route(
            "/desktop/update-config",
            get(desktop_config)
                .post(save_desktop_config)
                .delete(clear_desktop_config),
        )
        .route("/local/shutdown", post(close_local))
        .route("/settings", get(settings))
        .route("/codex/device", get(link_status).post(start_link))
        .route("/codex/backup/device", post(start_backup_link))
        .route(
            "/codex/accounts/{account}/device",
            post(start_numbered_link),
        )
        .route("/model", post(select_model))
        .route("/sessions", get(sessions).post(create))
        .route(
            "/sessions/{id}/model",
            get(chat_model).post(select_chat_model),
        )
        .route("/sessions/{id}/context", get(chat_context))
        .route(
            "/sessions/{id}/runs",
            get(history)
                .post(start_run)
                .layer(DefaultBodyLimit::max(chat_images::MAX_REQUEST_BYTES)),
        )
        .route("/runs/{id}", get(get_run))
        .route("/runs/{id}/images/{slot}", get(chat_images::serve))
        .route("/runs/{id}/profile", get(run_profile))
        .route("/runs/{id}/events", get(events))
        .route("/runs/{id}/cancel", post(cancel))
        .route_layer(middleware::from_fn_with_state(app.clone(), auth));
    Router::new()
        .merge(web_login::routes())
        .route("/", get(|| async {
            Html(include_str!("../web/index.html").replace("</head>", include_str!("../web/pwa-head.html")))
        }))
        .route("/manifest.webmanifest", get(|| async { ([(header::CONTENT_TYPE,"application/manifest+json")], include_str!("../web/manifest.webmanifest")) }))
        .route("/icon-192.png", get(|| async { ([(header::CONTENT_TYPE,"image/png")], include_bytes!("../web/icon-192.png").as_slice()) }))
        .route("/icon-512.png", get(|| async { ([(header::CONTENT_TYPE,"image/png")], include_bytes!("../web/icon-512.png").as_slice()) }))
        .route("/pwa.js", get(|| async { ([(header::CONTENT_TYPE,"text/javascript; charset=utf-8")], include_str!("../web/pwa.js")) }))
        .route("/service-worker.js", get(|| async { ([(header::CONTENT_TYPE,"text/javascript; charset=utf-8"),(header::CACHE_CONTROL,"no-cache")], include_str!("../web/service-worker.js")) }))
        .route("/desktop", get(|| async {
            Html(include_str!("../web/index.html").replace("<body>", r#"<body class="desktop">"#))
        }))
        .route("/workbench-assistant.js", get(|| async { ([(header::CONTENT_TYPE,"text/javascript; charset=utf-8")], include_str!("../web/workbench-assistant.js")) }))
        .route("/workbench-improvements.js", get(|| async { ([(header::CONTENT_TYPE,"text/javascript; charset=utf-8")], include_str!("../web/workbench-improvements.js")) }))
        .route("/workbench-editor.js", get(|| async { ([(header::CONTENT_TYPE,"text/javascript; charset=utf-8")], include_str!("../web/workbench-editor.js")) }))
        .route("/workbench-git.js", get(|| async { ([(header::CONTENT_TYPE,"text/javascript; charset=utf-8")], include_str!("../web/workbench-git.js")) }))
        .route("/workbench.js", get(|| async { ([(header::CONTENT_TYPE,"text/javascript; charset=utf-8")], include_str!("../web/workbench.js")) }))
        .route("/vendor/xterm/xterm.js", get(|| async { ([(header::CONTENT_TYPE,"text/javascript; charset=utf-8")], include_str!("../web/vendor/xterm/xterm.js")) }))
        .route("/vendor/xterm/addon-fit.js", get(|| async { ([(header::CONTENT_TYPE,"text/javascript; charset=utf-8")], include_str!("../web/vendor/xterm/addon-fit.js")) }))
        .route("/vendor/xterm/xterm.css", get(|| async { ([(header::CONTENT_TYPE,"text/css; charset=utf-8")], include_str!("../web/vendor/xterm/xterm.css")) }))
        .route("/desktop.js", get(|| async { ([(header::CONTENT_TYPE,"text/javascript; charset=utf-8")], include_str!("../web/desktop.js")) }))
        .route("/chat-images.js", get(|| async { ([(header::CONTENT_TYPE,"text/javascript; charset=utf-8")], include_str!("../web/chat-images.js")) }))
        .route("/app.js", get(|| async { ([(header::CONTENT_TYPE,"text/javascript; charset=utf-8")],include_str!("../web/app.js")) }))
        .route("/projects.js", get(|| async { ([(header::CONTENT_TYPE,"text/javascript; charset=utf-8")],include_str!("../web/projects.js")) }))
        .route("/memory.js", get(|| async { ([(header::CONTENT_TYPE,"text/javascript; charset=utf-8")],include_str!("../web/memory.js")) }))
        .route("/chat-server.js", get(|| async { ([(header::CONTENT_TYPE,"text/javascript; charset=utf-8")],include_str!("../web/chat-server.js")) }))
        .route("/servers.js", get(|| async { ([(header::CONTENT_TYPE,"text/javascript; charset=utf-8")],include_str!("../web/servers.js")) }))
        .route("/summary.js", get(|| async { ([(header::CONTENT_TYPE,"text/javascript; charset=utf-8")],include_str!("../web/summary.js")) }))
        .route("/style.css", get(|| async { ([(header::CONTENT_TYPE,"text/css; charset=utf-8")],include_str!("../web/style.css")) }))
        .route("/health", get(|| async { Json(json!({"status":"alive"})) }))
        .nest("/api", api)
        .layer(middleware::from_fn(async |req: Request, next: Next| {
            let auth = req.uri().path().starts_with("/web-auth/");
            let mut response = next.run(req).await;
            if auth { response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store")); }
            response.headers_mut().insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(
                "default-src 'self'; script-src 'self'; style-src 'self'; style-src-elem 'self' 'unsafe-inline'; img-src 'self' blob:; frame-ancestors 'none'; base-uri 'none'"
            ));
            response.headers_mut().insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
            response
        }))
        .with_state(app)
}

fn owner_token(data: &Path) -> io::Result<String> {
    let path = data.join("owner-token");
    if path.exists() {
        let token = fs::read_to_string(path)?.trim().to_owned();
        if token.len() < 32 {
            return Err(io::Error::other("El token guardado no es válido."));
        }
        return Ok(token);
    }
    let token = random_token();
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(token.as_bytes())?;
    Ok(token)
}

fn random_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

async fn spawn_provider(
    bin: &Path,
    home: &Path,
    api_key: Option<&str>,
) -> io::Result<(OpenCode, Child)> {
    let socket = TcpListener::bind("127.0.0.1:0").await?;
    let port = socket.local_addr()?.port();
    drop(socket);
    for folder in ["workspace", "data", "config", "state", "cache"] {
        fs::create_dir_all(home.join(folder))?;
    }
    let password = random_token();
    let client = OpenCode::new(&format!("http://127.0.0.1:{port}"), Some(password.clone()))
        .map_err(io::Error::other)?;
    let mut command = Command::new(fs::canonicalize(bin)?);
    command
        .args(["--pure","serve","--hostname","127.0.0.1","--port",&port.to_string()])
        .current_dir(home.join("workspace"))
        .env("OPENCODE_SERVER_PASSWORD",password)
        .env("OPENCODE_SERVER_USERNAME","opencode")
        .env_remove("OPENAI_API_KEY")
        .env_remove("ORQUESTOR_PARENT_TOKEN")
        .env("XDG_DATA_HOME",home.join("data"))
        .env("XDG_CONFIG_HOME",home.join("config"))
        .env("XDG_STATE_HOME",home.join("state"))
        .env("XDG_CACHE_HOME",home.join("cache"))
        .env("OPENCODE_CONFIG_CONTENT",r#"{"permission":{"*":"deny"},"share":"disabled","autoupdate":false,"enabled_providers":["openai"]}"#)
        .stdin(Stdio::null()).stdout(Stdio::null()).kill_on_drop(true);
    if let Some(secret) = api_key {
        command.env("OPENAI_API_KEY", secret);
    }
    let mut child = command.spawn()?;
    let ready = time::timeout(Duration::from_secs(20), async {
        loop {
            if let Some(exit) = child.try_wait()? {
                return Err(io::Error::other(format!("OpenCode se cerró: {exit}")));
            }
            if client.healthy().await {
                return Ok(());
            }
            time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .map_err(|_| io::Error::other("OpenCode no inició a tiempo."))?;
    ready?;
    Ok((client, child))
}

fn main() {
    workbench::maybe_run_chat_shell();
    daemon_main();
}

#[tokio::main]
async fn daemon_main() {
    if let Some(result) = servers::askpass() {
        std::process::exit(i32::from(result.is_err()));
    }
    if let Err(error) = serve().await {
        eprintln!("Orquestrator: {error}");
        std::process::exit(1);
    }
}

async fn serve() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let profile = profile::Profile::load(args.profile.as_deref())?;
    let default_update_dir = args.data.is_none().then(|| data_path(false)).transpose()?;
    let data = fs::canonicalize({
        let directory = match args.data {
            Some(path) => path,
            None => data_path(args.demo)?,
        };
        fs::create_dir_all(&directory)?;
        directory
    })?;
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(data.join("daemon.lock"))?;
    fs2::FileExt::try_lock_exclusive(&lock)
        .map_err(|_| io::Error::other("Ya hay un daemon usando esta carpeta de datos."))?;
    let listener = TcpListener::bind(("127.0.0.1", args.port)).await?;
    let owner = owner_token(&data)?;
    let web_login = web_login::WebLogin::open(&data, args.web_setup)?;
    let db = Db::open(&data.join("chat.sqlite"))?;
    let api_mode = args.openai_api_key_file.is_some();
    let api_key = args
        .openai_api_key_file
        .as_deref()
        .map(fs::read_to_string)
        .transpose()?;
    let api_key = api_key.as_deref().map(str::trim);
    if api_key.is_some_and(|key| {
        key.is_empty() || key.len() > 1024 || key.bytes().any(|byte| !byte.is_ascii_graphic())
    }) {
        return Err(io::Error::other(
            "El archivo de clave API debe contener una clave en una sola línea.",
        )
        .into());
    }
    let mut managed = Vec::new();
    let provider = if args.demo {
        Provider::Demo
    } else if let Some(url) = args.opencode_url {
        Provider::Codex(OpenCode::new(
            &url,
            std::env::var("OPENCODE_SERVER_PASSWORD").ok(),
        )?)
    } else {
        let bin = args
            .opencode_bin
            .unwrap_or(std::env::current_exe()?.with_file_name(if cfg!(windows) {
                "opencode.exe"
            } else {
                "opencode"
            }));
        let home = data.join(if api_mode { "opencode-api" } else { "opencode" });
        let (mut provider, child) = spawn_provider(&bin, &home, api_key).await.map_err(
            |error| {
                io::Error::other(format!(
                    "No se pudo iniciar OpenCode en {}. Usá --demo para probar sin cuenta. {error}",
                    bin.display()
                ))
            },
        )?;
        managed.push(child);
        let accounts = args
            .codex_accounts
            .unwrap_or(if args.codex_backup { 2 } else { 1 });
        for index in 1..accounts {
            let name = if index == 1 {
                "opencode-backup".to_owned()
            } else {
                format!("opencode-backup-{index}")
            };
            let (backup, child) = spawn_provider(&bin, &data.join(name), None).await?;
            managed.push(child);
            provider.add_backup(backup);
        }
        Provider::Codex(provider)
    };
    let app = Arc::new(App {
        db,
        provider,
        api_mode,
        profile,
        owner,
        web_login,
        parent_token: std::env::var("ORQUESTOR_PARENT_TOKEN").ok(),
        update_dir: default_update_dir.unwrap_or_else(|| data.clone()),
        control: Mutex::new(Control {
            active: HashMap::new(),
            link: Link::Idle,
            link_account: 0,
        }),
        server_tests: servers::ServerTests::default(),
        workspace_proposals: servers::WorkspaceProposals::default(),
        project_worktrees: data.join("worktrees"),
        improvement_runner: workbench::ImprovementRunner::default(),
        terminals: workbench::Terminals::default(),
        shutdown: CancellationToken::new(),
    });
    tokio::spawn(projects::schedule(app.clone()));
    let address = format!("http://{}", listener.local_addr()?);
    println!(
        "Panel: {address}\nToken del panel: {}\nDejá esta ventana abierta mientras usás el chat.",
        app.owner
    );
    if !args.no_browser
        && let Err(error) = open_url(&address)
    {
        eprintln!("Abrí el panel en el navegador: {error}");
    }
    let stop = app.shutdown.clone();
    axum::serve(listener, router(app.clone()))
        .with_graceful_shutdown(async move {
            tokio::select! { _ = shutdown_signal() => {}, _ = stop.cancelled() => {} }
            stop.cancel();
        })
        .await?;
    app.terminals.close_all();
    let _ = time::timeout(Duration::from_secs(24), async {
        while app.improvement_runner.is_running()
            || workbench::improvement_application_in_progress()
            || !app.control.lock().unwrap().active.is_empty()
        {
            time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    for mut child in managed {
        let _ = child.kill().await;
    }
    Ok(())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        if let Ok(mut terminate) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {},
                _ = terminate.recv() => {},
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
