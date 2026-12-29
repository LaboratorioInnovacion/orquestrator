use crate::{Api, ApiError, App, bad, random_token, unavailable};
use argon2::{
    Argon2,
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use uuid::Uuid;

const COOKIE: &str = "__Host-orquestrator-panel";
const SESSION_SECONDS: u64 = 8 * 60 * 60;
const MAX_SESSIONS: usize = 16;

pub struct WebLogin {
    account_path: PathBuf,
    setup_path: PathBuf,
    state: Mutex<LoginState>,
    operation: tokio::sync::Mutex<()>,
}

struct LoginState {
    account: Option<Account>,
    setup: Option<String>,
    sessions: HashMap<String, Instant>,
    attempts: u8,
    window_end: Instant,
}

#[derive(Clone, Deserialize, Serialize)]
struct Account {
    username: String,
    hash: String,
}

#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: String,
    code: Option<String>,
}

impl WebLogin {
    pub fn open(directory: &Path, setup: bool) -> io::Result<Self> {
        let account_path = directory.join("web-account.json");
        let setup_path = directory.join("web-setup-code");
        let account = match fs::read(&account_path) {
            Ok(raw) => {
                let account: Account = serde_json::from_slice(&raw).map_err(io::Error::other)?;
                PasswordHash::new(&account.hash)
                    .map_err(|_| io::Error::other("La cuenta web guardada no es válida."))?;
                Some(account)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        let setup = if setup && account.is_none() {
            let code = random_token();
            save_private(&setup_path, code.as_bytes(), true)?;
            Some(code)
        } else {
            None
        };
        Ok(Self {
            account_path,
            setup_path,
            state: Mutex::new(LoginState {
                account,
                setup,
                sessions: HashMap::new(),
                attempts: 0,
                window_end: Instant::now(),
            }),
            operation: tokio::sync::Mutex::new(()),
        })
    }

    pub fn authenticated(&self, headers: &HeaderMap) -> bool {
        if headers
            .get("sec-fetch-site")
            .is_some_and(|site| site != "same-origin")
        {
            return false;
        }
        let Some(token) = session_cookie(headers) else {
            return false;
        };
        self.state
            .lock()
            .unwrap()
            .sessions
            .get(token)
            .is_some_and(|expires| Instant::now() < *expires)
    }

    fn throttle(&self) -> Api<tokio::sync::MutexGuard<'_, ()>> {
        let limited = || {
            ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                "Esperá un momento antes de volver a intentar.",
            )
        };
        let operation = self.operation.try_lock().map_err(|_| limited())?;
        let mut state = self.state.lock().unwrap();
        let now = Instant::now();
        if now >= state.window_end {
            state.attempts = 0;
            state.window_end = now + Duration::from_secs(60);
        }
        if state.attempts >= 10 {
            return Err(limited());
        }
        state.attempts += 1;
        Ok(operation)
    }

    fn issue(&self) -> Response {
        let token = random_token();
        let mut state = self.state.lock().unwrap();
        let now = Instant::now();
        state.sessions.retain(|_, until| *until > now);
        if state.sessions.len() >= MAX_SESSIONS
            && let Some(oldest) = state
                .sessions
                .iter()
                .min_by_key(|(_, until)| *until)
                .map(|(key, _)| key.clone())
        {
            state.sessions.remove(&oldest);
        }
        state
            .sessions
            .insert(token.clone(), now + Duration::from_secs(SESSION_SECONDS));
        state.attempts = 0;
        cookie_response(&token, SESSION_SECONDS, json!({"authenticated":true}))
    }
}

fn save_private(path: &Path, bytes: &[u8], replace: bool) -> io::Result<()> {
    use std::io::Write as _;
    let directory = path
        .parent()
        .ok_or_else(|| io::Error::other("Ruta de autenticación inválida."))?;
    let mut temp = tempfile::NamedTempFile::new_in(directory)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    if replace {
        temp.persist(path)?;
    } else {
        temp.persist_noclobber(path)?;
    }
    Ok(())
}

fn session_cookie(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|part| {
            let (name, value) = part.trim().split_once('=')?;
            (name == COOKIE && value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()))
                .then_some(value)
        })
}

fn cookie_response(value: &str, age: u64, payload: Value) -> Response {
    let cookie =
        format!("{COOKIE}={value}; Path=/; Max-Age={age}; Secure; HttpOnly; SameSite=Strict");
    let mut response = Json(payload).into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_str(&cookie).expect("cookie ASCII"),
    );
    response
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/web-auth/status", get(status))
        .route("/web-auth/setup", post(setup))
        .route("/web-auth/login", post(login))
        .route("/web-auth/logout", post(logout))
        .layer(DefaultBodyLimit::max(8 * 1024))
}

async fn status(State(app): State<Arc<App>>, headers: HeaderMap) -> Json<Value> {
    let authenticated = app.web_login.authenticated(&headers);
    let state = app.web_login.state.lock().unwrap();
    let mode = if state.account.is_some() {
        "password"
    } else if state.setup.is_some() {
        "setup"
    } else {
        "token"
    };
    Json(json!({"mode":mode,"authenticated":authenticated}))
}

async fn setup(State(app): State<Arc<App>>, Json(input): Json<Credentials>) -> Api<Response> {
    let login = &app.web_login;
    let _attempt = login.throttle()?;
    {
        let state = login.state.lock().unwrap();
        if !state
            .setup
            .as_deref()
            .zip(input.code.as_deref())
            .is_some_and(|(expected, code)| bool::from(expected.as_bytes().ct_eq(code.as_bytes())))
        {
            return Err(ApiError(
                StatusCode::UNAUTHORIZED,
                "El código de configuración es inválido o ya fue usado.",
            ));
        }
    }
    if !(3..=40).contains(&input.username.len())
        || !input
            .username
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err(bad(
            "Usá un usuario de 3 a 40 caracteres con letras, números, puntos, guiones o guiones bajos.",
        ));
    }
    if input.password.chars().count() < 12 || input.password.len() > 512 {
        return Err(bad(
            "Elegí una contraseña de al menos 12 caracteres y hasta 512 bytes.",
        ));
    }
    let account = tokio::task::spawn_blocking(move || {
        let salt = SaltString::encode_b64(Uuid::new_v4().as_bytes()).ok()?;
        let hash = Argon2::default()
            .hash_password(input.password.as_bytes(), &salt)
            .ok()?
            .to_string();
        Some(Account {
            username: input.username,
            hash,
        })
    })
    .await
    .ok()
    .flatten()
    .ok_or_else(|| unavailable("No se pudo crear la cuenta web."))?;
    let raw = serde_json::to_vec(&account)
        .map_err(|_| unavailable("No se pudo guardar la cuenta web."))?;
    save_private(&login.account_path, &raw, false)
        .map_err(|_| unavailable("No se pudo guardar la cuenta web."))?;
    {
        let mut state = login.state.lock().unwrap();
        state.account = Some(account);
        state.setup = None;
    }
    let _ = fs::remove_file(&login.setup_path);
    Ok(login.issue())
}

async fn login(State(app): State<Arc<App>>, Json(input): Json<Credentials>) -> Api<Response> {
    let login = &app.web_login;
    let _attempt = login.throttle()?;
    let denied = || {
        ApiError(
            StatusCode::UNAUTHORIZED,
            "Usuario o contraseña incorrectos.",
        )
    };
    let account = login
        .state
        .lock()
        .unwrap()
        .account
        .clone()
        .ok_or_else(denied)?;
    if input.password.len() > 512 || input.username.len() > 40 {
        return Err(denied());
    }
    let valid = tokio::task::spawn_blocking(move || {
        let hash = PasswordHash::new(&account.hash).expect("hash validado");
        let password_ok = Argon2::default()
            .verify_password(input.password.as_bytes(), &hash)
            .is_ok();
        password_ok && bool::from(input.username.as_bytes().ct_eq(account.username.as_bytes()))
    })
    .await
    .map_err(|_| unavailable("No se pudo validar la contraseña."))?;
    if !valid {
        return Err(denied());
    }
    Ok(login.issue())
}

async fn logout(State(app): State<Arc<App>>, headers: HeaderMap, Json(_): Json<Value>) -> Response {
    if let Some(token) = session_cookie(&headers) {
        app.web_login.state.lock().unwrap().sessions.remove(token);
    }
    cookie_response("", 0, json!({"authenticated":false}))
}
