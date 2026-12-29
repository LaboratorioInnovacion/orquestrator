use super::*;
use axum::{
    Json, Router,
    body::to_bytes,
    extract::Request,
    http::{Method, StatusCode},
};
use ratatui::{Terminal, backend::TestBackend};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

struct StubState {
    settings: Value,
    chat_models: HashMap<String, Value>,
    mutations: Vec<(String, Value)>,
    fail_settings: bool,
    fail_model: bool,
}

struct Stub {
    state: Arc<Mutex<StubState>>,
    server: JoinHandle<()>,
}

impl Stub {
    async fn open() -> (Self, Chat) {
        let state = Arc::new(Mutex::new(StubState {
            settings: json!({
                "demo": false, "api_mode": false, "connected": false,
                "selected": "alpha", "link": {"state": "idle"}, "link_account": 0,
                "models": [{"id": "alpha", "name": "Alpha"}, {"id": "beta", "name": "Beta"}]
            }),
            chat_models: HashMap::new(),
            mutations: vec![],
            fail_settings: false,
            fail_model: false,
        }));
        let handler_state = state.clone();
        let app = Router::new().fallback(move |request: Request| {
            let state = handler_state.clone();
            async move {
                let (parts, body) = request.into_parts();
                let path = parts.uri.path();
                let mut status = StatusCode::OK;
                let reply = if parts.method == Method::GET {
                    let state = state.lock().unwrap();
                    match path {
                        "/api/interface" => json!({"engine":"orquestrator-rust","demo":false}),
                        "/api/settings" if state.fail_settings => {
                            status = StatusCode::SERVICE_UNAVAILABLE;
                            json!({"error":"Stub settings unavailable"})
                        }
                        "/api/settings" => state.settings.clone(),
                        "/api/sessions" | "/api/sessions/one/runs" => json!([]),
                        "/api/sessions/one/model" | "/api/sessions/two/model" => {
                            json!({"selected": state.chat_models.get(path)})
                        }
                        _ => {
                            status = StatusCode::NOT_FOUND;
                            json!({"error":"Unexpected read"})
                        }
                    }
                } else {
                    let body = to_bytes(body, 4096).await.unwrap();
                    let body: Value = serde_json::from_slice(&body).unwrap();
                    let mut state = state.lock().unwrap();
                    state.mutations.push((path.into(), body.clone()));
                    match path {
                        "/api/sessions/one/model" if state.fail_model => {
                            status = StatusCode::CONFLICT;
                            json!({"error":"Stub model rejected"})
                        }
                        "/api/sessions/one/model" => {
                            state.chat_models.insert(path.into(), body["model"].clone());
                            json!({"selected":body["model"]})
                        }
                        "/api/model" => {
                            state.settings["selected"] = body["model"].clone();
                            json!({"selected":body["model"]})
                        }
                        "/api/codex/device" => json!({"state":"starting"}),
                        _ => {
                            status = StatusCode::NOT_FOUND;
                            json!({"error":"Unexpected mutation"})
                        }
                    }
                };
                (status, Json(reply))
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let data = tempfile::tempdir().unwrap();
        std::fs::write(data.path().join("owner-token"), "loopback-test-token").unwrap();
        let daemon = DaemonSession::open(false, port, Some(data.path().into()))
            .await
            .unwrap();
        let settings = daemon.client.get("/settings").await.unwrap();
        let (tx, _) = mpsc::channel(1);
        (
            Self { state, server },
            Chat::new(daemon.client, settings, tx),
        )
    }

    fn mutations(&self) -> Vec<(String, Value)> {
        self.state.lock().unwrap().mutations.clone()
    }
}

impl Drop for Stub {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn press(app: &mut Chat, code: KeyCode) {
    assert!(
        !app.key(KeyEvent::new(code, KeyModifiers::NONE))
            .await
            .unwrap()
    );
}

async fn ctrl(app: &mut Chat, key: char) {
    assert!(
        !app.key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::CONTROL))
            .await
            .unwrap()
    );
}

async fn type_text(app: &mut Chat, text: &str) {
    for ch in text.chars() {
        press(app, KeyCode::Char(ch)).await;
    }
}

async fn loaded(app: &mut Chat) {
    let response = app.picker.as_mut().unwrap().await.unwrap();
    app.finish_picker(response);
}

fn screen(app: &Chat) -> String {
    let mut terminal = Terminal::new(TestBackend::new(82, 24)).unwrap();
    terminal.draw(|frame| render(frame, app)).unwrap();
    terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect()
}

fn session(id: &str) -> Session {
    Session {
        id: id.into(),
        title: format!("Chat {id}"),
        last_run: None,
        last_state: None,
    }
}

#[tokio::test]
async fn slash_and_palette_share_actual_commands_and_keyboard_navigation() {
    let (stub, mut app) = Stub::open().await;
    press(&mut app, KeyCode::Char('/')).await;
    let visible = screen(&app);
    for name in ["/connect", "/models", "/new", "/sessions"] {
        assert!(visible.contains(name));
    }
    assert!(!visible.contains("Salir"));
    press(&mut app, KeyCode::Down).await;
    assert!(screen(&app).contains("› /models"));
    press(&mut app, KeyCode::Up).await;
    assert!(screen(&app).contains("› /connect"));
    type_text(&mut app, "unknown").await;
    assert!(screen(&app).contains("No hay comandos que coincidan"));
    press(&mut app, KeyCode::Enter).await;
    press(&mut app, KeyCode::Esc).await;
    assert!(app.input.is_empty());

    type_text(&mut app, "unfinished draft").await;
    ctrl(&mut app, 'p').await;
    type_text(&mut app, "/mod").await;
    assert!(screen(&app).contains("› /models"));
    press(&mut app, KeyCode::Esc).await;
    assert_eq!(app.input, "unfinished draft");
    ctrl(&mut app, 'm').await;
    assert!(app.menu == Some(Menu::Models));
    press(&mut app, KeyCode::Esc).await;
    assert!(app.picker.is_none());
    ctrl(&mut app, 'n').await;
    assert!(app.input.is_empty());

    type_text(&mut app, "/ses").await;
    press(&mut app, KeyCode::Enter).await;
    assert!(app.menu == Some(Menu::Sessions));
    press(&mut app, KeyCode::Esc).await;
    ctrl(&mut app, 'o').await;
    assert!(app.menu == Some(Menu::Sessions));
    press(&mut app, KeyCode::Esc).await;
    app.current = Some(session("one"));
    type_text(&mut app, "/new").await;
    press(&mut app, KeyCode::Enter).await;
    assert!(app.current.is_none());
    assert!(stub.mutations().is_empty());
}

#[tokio::test]
async fn device_start_requires_explicit_confirmation_in_supported_mode() {
    let (stub, mut app) = Stub::open().await;
    type_text(&mut app, "/con").await;
    assert!(screen(&app).contains("› /connect"));
    press(&mut app, KeyCode::Enter).await;
    assert!(screen(&app).contains("Consultando el modo"));
    loaded(&mut app).await;
    assert!(screen(&app).contains("Cuenta principal de Codex"));
    assert!(screen(&app).contains("no conectada"));
    press(&mut app, KeyCode::Enter).await;
    press(&mut app, KeyCode::Esc).await;
    assert!(stub.mutations().is_empty());

    for (patch, expected) in [
        (json!({"demo":true}), "Modo demo"),
        (json!({"api_mode":true}), "Clave de API"),
        (json!({"api_mode":null}), "No se pudo determinar"),
        (
            json!({"link":{"state":"waiting"},"link_account":1}),
            "Otra cuenta",
        ),
    ] {
        for (key, value) in patch.as_object().unwrap() {
            stub.state.lock().unwrap().settings[key] = value.clone();
        }
        type_text(&mut app, "/con").await;
        press(&mut app, KeyCode::Enter).await;
        loaded(&mut app).await;
        assert!(screen(&app).contains(expected));
        press(&mut app, KeyCode::Char('s')).await;
        assert!(app.menu == Some(Menu::Connect));
        assert!(stub.mutations().is_empty());
        press(&mut app, KeyCode::Esc).await;
        let mut state = stub.state.lock().unwrap();
        state.settings["demo"] = json!(false);
        state.settings["api_mode"] = json!(false);
        state.settings["link"] = json!({"state":"idle"});
    }

    type_text(&mut app, "/con").await;
    press(&mut app, KeyCode::Enter).await;
    loaded(&mut app).await;
    press(&mut app, KeyCode::Char('s')).await;
    assert!(app.menu == Some(Menu::Device));
    assert_eq!(stub.mutations(), [("/api/codex/device".into(), json!({}))]);
}

#[tokio::test]
async fn model_selection_changes_only_the_visible_scope_and_preserves_the_draft() {
    let (stub, mut app) = Stub::open().await;
    app.load(session("one")).await.unwrap();
    type_text(&mut app, "/mod").await;
    press(&mut app, KeyCode::Enter).await;
    loaded(&mut app).await;
    assert!(screen(&app).contains("Modelo efectivo (hereda el predeterminado): alpha"));
    press(&mut app, KeyCode::Esc).await;
    assert!(stub.mutations().is_empty());

    type_text(&mut app, "keep this draft").await;
    press(&mut app, KeyCode::Left).await;
    app.scroll = 4;
    ctrl(&mut app, 't').await;
    loaded(&mut app).await;
    press(&mut app, KeyCode::Down).await;
    press(&mut app, KeyCode::Enter).await;
    assert_eq!(app.effective_model(), Some("beta"));
    assert_eq!(app.current.as_ref().unwrap().id, "one");
    assert_eq!(app.input, "keep this draft");
    assert_eq!(app.cursor, app.input.len() - 1);
    assert_eq!(app.scroll, 4);
    assert_eq!(
        stub.mutations(),
        [("/api/sessions/one/model".into(), json!({"model":"beta"}))]
    );
    let other: ModelSelection = app.client.get("/sessions/two/model").await.unwrap();
    let settings: Settings = app.client.get("/settings").await.unwrap();
    assert!(other.selected.is_none());
    assert_eq!(settings.selected.as_deref(), Some("alpha"));

    app.load(session("one")).await.unwrap();
    assert_eq!(app.effective_model(), Some("beta"));
    ctrl(&mut app, 'n').await;
    type_text(&mut app, "/mod").await;
    press(&mut app, KeyCode::Enter).await;
    loaded(&mut app).await;
    assert!(screen(&app).contains("Predeterminado para chats sin modelo propio"));
    press(&mut app, KeyCode::Down).await;
    press(&mut app, KeyCode::Enter).await;
    assert_eq!(app.effective_model(), Some("beta"));
    assert_eq!(
        stub.mutations(),
        [
            ("/api/sessions/one/model".into(), json!({"model":"beta"})),
            ("/api/model".into(), json!({"model":"beta"})),
        ]
    );
}

#[tokio::test]
async fn model_loading_empty_catalog_and_errors_are_distinct() {
    let (stub, mut app) = Stub::open().await;
    ctrl(&mut app, 't').await;
    assert!(screen(&app).contains("Cargando modelos"));
    let models = std::mem::replace(
        &mut stub.state.lock().unwrap().settings["models"],
        json!([]),
    );
    loaded(&mut app).await;
    assert!(screen(&app).contains("No hay modelos disponibles"));
    press(&mut app, KeyCode::Enter).await;
    assert!(stub.mutations().is_empty());

    stub.state.lock().unwrap().settings["diagnostic"] = json!("Stub catalog error");
    ctrl(&mut app, 't').await;
    loaded(&mut app).await;
    assert!(screen(&app).contains("No se pudo cargar el catálogo: Stub catalog error"));
    {
        let mut state = stub.state.lock().unwrap();
        state.settings["diagnostic"] = Value::Null;
        state.settings["models"] = models;
        state.fail_settings = true;
    }
    ctrl(&mut app, 't').await;
    loaded(&mut app).await;
    assert!(screen(&app).contains("No se pudieron cargar los modelos: Stub settings unavailable"));
    press(&mut app, KeyCode::Enter).await;
    assert!(stub.mutations().is_empty());

    press(&mut app, KeyCode::Esc).await;
    stub.state.lock().unwrap().fail_settings = false;
    stub.state.lock().unwrap().fail_model = true;
    app.load(session("one")).await.unwrap();
    type_text(&mut app, "draft").await;
    ctrl(&mut app, 't').await;
    loaded(&mut app).await;
    press(&mut app, KeyCode::Down).await;
    press(&mut app, KeyCode::Enter).await;
    assert!(screen(&app).contains("No se guardó el modelo: Stub model rejected"));
    assert_eq!(app.effective_model(), Some("alpha"));
    assert_eq!(app.input, "draft");
    assert_eq!(
        stub.mutations(),
        [("/api/sessions/one/model".into(), json!({"model":"beta"}))]
    );
}
