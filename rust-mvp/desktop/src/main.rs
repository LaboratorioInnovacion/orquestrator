#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod updates;

use orquestrator_rust::local::{DaemonSession, INSTALL_ROUTE, UPDATE_ROUTE, data_path, open_url};
use serde_json::json;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tauri::{
    AppHandle, Manager, RunEvent, Url, WebviewUrl, WebviewWindowBuilder, webview::NewWindowResponse,
};
use tauri_plugin_updater::Update;
use tokio::sync::Mutex;

const OPENAI: &str = "https://auth.openai.com/codex/device";

#[derive(Default)]
struct Runtime {
    daemon: Mutex<Option<DaemonSession>>,
    pending: Mutex<Option<Update>>,
    writing: AtomicBool,
    exiting: AtomicBool,
}

fn main() -> tauri::Result<()> {
    let demo = std::env::args().any(|arg| arg == "--demo");
    let runtime = Arc::new(Runtime::default());
    let setup = runtime.clone();
    let application = tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(move |app| {
            let handle = app.handle().clone();
            let data = data_path(false)?;
            let binary = if cfg!(target_os = "linux") && std::env::var_os("APPIMAGE").is_some() {
                Some(app.path().resource_dir()?.join("orquestrator-rust"))
            } else {
                None
            };
            let daemon = tauri::async_runtime::block_on(DaemonSession::open_with_binary(
                demo,
                if demo { 3301 } else { 3300 },
                None,
                binary,
            ));
            return match daemon {
                Ok(daemon) => {
                    let origin = Url::parse(&daemon.client.address)?;
                    let token = daemon.client.token.clone();
                    setup.daemon.blocking_lock().replace(daemon);
                    window(&handle, origin, token, setup.clone(), data)
                }
                Err(error) => {
                    let text = serde_json::to_string(&error.to_string())?;
                    WebviewWindowBuilder::new(&handle,"main",WebviewUrl::App("index.html".into()))
                        .title("Orquestrator").inner_size(620.,300.)
                        .initialization_script(format!("document.addEventListener('DOMContentLoaded', () => {{document.body.textContent={text};}});"))
                        .build()?;
                    Ok(())
                }
            };
        })
        .build(tauri::generate_context!())?;
    application.run(move |handle, event| {
        if let RunEvent::ExitRequested { api, .. } = event {
            if runtime.exiting.load(Ordering::Acquire) {
                return;
            }
            api.prevent_exit();
            if runtime.writing.load(Ordering::Acquire) {
                return;
            }
            let handle = handle.clone();
            let runtime = runtime.clone();
            tauri::async_runtime::spawn(async move {
                if runtime.exiting.swap(true, Ordering::AcqRel) {
                    return;
                }
                shut_down(&runtime).await;
                handle.exit(0);
            });
        }
    });
    Ok(())
}

fn window(
    handle: &AppHandle,
    origin: Url,
    token: String,
    state: Arc<Runtime>,
    data: PathBuf,
) -> Result<(), Box<dyn std::error::Error>> {
    let source = origin.join("/desktop")?;
    let location = serde_json::to_string(&origin.origin().ascii_serialization())?;
    let secret = serde_json::to_string(&token)?;
    let script = format!(
        "if(location.origin==={location} && location.pathname==='/desktop'){{window.orquestratorDesktopToken={secret};}}"
    );
    let app = handle.clone();
    WebviewWindowBuilder::new(handle, "main", WebviewUrl::External(source))
        .title("Orquestrator")
        .inner_size(1180., 780.)
        .min_inner_size(480., 420.)
        .initialization_script(script)
        .on_new_window(|url, _| {
            if url.as_str() == OPENAI {
                let _ = open_url(OPENAI);
            }
            NewWindowResponse::Deny
        })
        .on_navigation(move |url| {
            if url.origin() != origin.origin() {
                return false;
            }
            match url.path() {
                "/desktop" => true,
                UPDATE_ROUTE | INSTALL_ROUTE => {
                    let operation = url.path() == INSTALL_ROUTE;
                    let app = app.clone();
                    let state = state.clone();
                    let data = data.clone();
                    tauri::async_runtime::spawn(async move {
                        update_button(&app, &state, &data, operation).await;
                    });
                    false
                }
                _ => false,
            }
        })
        .build()?;
    Ok(())
}

fn status(handle: &AppHandle, text: &str, install: bool, busy: bool) {
    if let Some(window) = handle.get_webview_window("main") {
        let value = json!({"text":text,"install":install,"busy":busy});
        let _ = window.eval(format!("window.onDesktopUpdate?.({value})"));
    }
}

async fn shut_down(runtime: &Runtime) {
    let daemon = runtime.daemon.lock().await.take();
    if let Some(daemon) = daemon {
        let _ = daemon.close().await;
    }
}

async fn update_button(
    handle: &AppHandle,
    runtime: &Runtime,
    data: &std::path::Path,
    install: bool,
) {
    if runtime.exiting.load(Ordering::Acquire) || runtime.writing.swap(true, Ordering::AcqRel) {
        return;
    }
    if install {
        if let Some(update) = runtime.pending.lock().await.take() {
            status(handle, "Descargando y verificando la firma…", false, true);
            match update.download(|_, _| {}, || {}).await {
                Ok(bytes) => {
                    status(handle, "Instalando la actualización…", false, true);
                    // Stop the daemon we own before an installer replaces the bundled executables.
                    shut_down(runtime).await;
                    if let Err(error) = update.install(bytes) {
                        eprintln!("Instalación: {error}");
                        status(
                            handle,
                            "La instalación falló. Volvé a abrir Orquestrator para recuperar el panel.",
                            false,
                            false,
                        );
                    } else {
                        runtime.exiting.store(true, Ordering::Release);
                        handle.restart();
                    }
                }
                Err(error) => {
                    eprintln!("Descarga: {error}");
                    status(
                        handle,
                        "No se pudo descargar una actualización con firma válida.",
                        false,
                        false,
                    );
                }
            }
        } else {
            status(
                handle,
                "Buscá una actualización antes de instalarla.",
                false,
                false,
            );
        }
    } else {
        status(handle, "Buscando actualizaciones…", false, true);
        *runtime.pending.lock().await = None;
        match updates::find(handle, data).await {
            Ok(Some(update)) => {
                let message = format!(
                    "Versión {} disponible. Confirmá para instalarla.",
                    update.version
                );
                *runtime.pending.lock().await = Some(update);
                runtime.writing.store(false, Ordering::Release);
                status(handle, &message, true, false);
                return;
            }
            Ok(None) => status(
                handle,
                "Ya tenés la versión más reciente del canal configurado.",
                false,
                false,
            ),
            Err(error) => status(handle, &error, false, false),
        }
    }
    runtime.writing.store(false, Ordering::Release);
}
