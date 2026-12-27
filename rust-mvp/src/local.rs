use reqwest::Client;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    process::{Child, Command},
    time,
};
use uuid::Uuid;

pub const UPDATE_ROUTE: &str = "/desktop/update";
pub const INSTALL_ROUTE: &str = "/desktop/install";

pub fn data_path(demo: bool) -> io::Result<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
    };
    let mut path = base
        .ok_or_else(|| io::Error::other("Indicá la carpeta local con --data."))?
        .join("orquestrator-rust");
    if demo {
        path.push("demo");
    }
    Ok(path)
}

pub fn open_url(url: &str) -> io::Result<()> {
    let executable = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut process = std::process::Command::new(executable)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = process.wait();
    });
    Ok(())
}

#[derive(Clone)]
pub struct LocalClient {
    http: Client,
    pub address: String,
    pub token: String,
}

impl LocalClient {
    fn connect(address: String, token: String) -> io::Result<Self> {
        let http = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(2))
            .build()
            .map_err(io::Error::other)?;
        Ok(Self {
            http,
            address,
            token,
        })
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> io::Result<T> {
        self.decode(self.http.get(format!("{}/api{path}", self.address)))
            .await
    }

    pub async fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        body: impl Serialize,
    ) -> io::Result<T> {
        self.decode(
            self.http
                .post(format!("{}/api{path}", self.address))
                .json(&body),
        )
        .await
    }

    async fn decode<T: DeserializeOwned>(&self, request: reqwest::RequestBuilder) -> io::Result<T> {
        let response = request
            .bearer_auth(&self.token)
            .timeout(Duration::from_secs(16))
            .send()
            .await
            .map_err(|_| io::Error::other("No se pudo conectar con el daemon local."))?;
        if !response.status().is_success() {
            let status = response.status();
            let detail = response
                .json::<Value>()
                .await
                .ok()
                .and_then(|body| body["error"].as_str().map(str::to_owned));
            return Err(io::Error::other(
                detail.unwrap_or_else(|| format!("El daemon respondió HTTP {status}.")),
            ));
        }
        response.json().await.map_err(io::Error::other)
    }

    pub async fn events(&self, run: &str, after: i64) -> io::Result<reqwest::Response> {
        self.http
            .get(format!(
                "{}/api/runs/{run}/events?after={after}",
                self.address
            ))
            .bearer_auth(&self.token)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|_| io::Error::other("Se interrumpieron los eventos del daemon."))
    }
}

pub struct DaemonSession {
    pub client: LocalClient,
    managed: Option<(Child, String)>,
}

impl DaemonSession {
    pub async fn open(demo: bool, port: u16, path: Option<PathBuf>) -> io::Result<Self> {
        Self::open_with_binary(demo, port, path, None).await
    }

    pub async fn open_with_binary(
        demo: bool,
        port: u16,
        path: Option<PathBuf>,
        binary: Option<PathBuf>,
    ) -> io::Result<Self> {
        if port == 0 {
            return Err(io::Error::other(
                "Elegí un puerto fijo para conectar las interfaces.",
            ));
        }
        let explicit_path = path.is_some();
        let data = if let Some(path) = path {
            path
        } else {
            data_path(demo)?
        };
        let address = format!("http://127.0.0.1:{port}");
        if let Some(client) = Self::find(&address, &data, demo).await {
            return Ok(Self {
                client,
                managed: None,
            });
        }
        let name = if cfg!(windows) {
            "orquestrator-rust.exe"
        } else {
            "orquestrator-rust"
        };
        let binary = match binary {
            Some(binary) => binary,
            None => std::env::current_exe()?.with_file_name(name),
        };
        let nonce = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let mut command = Command::new(binary);
        command
            .arg("--no-browser")
            .arg("--port")
            .arg(port.to_string())
            .env("ORQUESTOR_PARENT_TOKEN", &nonce)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        if explicit_path {
            command.arg("--data").arg(&data);
        }
        #[cfg(windows)]
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        if demo {
            command.arg("--demo");
        }
        let mut child = command.spawn().map_err(|_| {
            io::Error::other("El ejecutable del daemon debe estar en la misma carpeta.")
        })?;
        for _ in 0..120 {
            if let Some(client) = Self::find(&address, &data, demo).await {
                let managed = child.try_wait()?.is_none().then_some((child, nonce));
                return Ok(Self { client, managed });
            }
            if child.try_wait()?.is_some() {
                return Err(io::Error::other(
                    "El daemon se cerró al iniciar. Revisá que OpenCode esté junto al ejecutable y que el puerto esté libre.",
                ));
            }
            time::sleep(Duration::from_millis(230)).await;
        }
        Err(io::Error::other("El daemon local no inició a tiempo."))
    }

    async fn find(address: &str, data: &Path, demo: bool) -> Option<LocalClient> {
        let token = fs::read_to_string(data.join("owner-token")).ok()?;
        let client = LocalClient::connect(address.to_owned(), token.trim().to_owned()).ok()?;
        let status: Value = client.get("/interface").await.ok()?;
        (status["engine"] == "orquestrator-rust" && status["demo"] == demo).then_some(client)
    }

    pub async fn close(mut self) -> io::Result<()> {
        if let Some((mut child, nonce)) = self.managed.take() {
            let _: io::Result<Value> = self
                .client
                .post("/local/shutdown", serde_json::json!({"nonce":nonce}))
                .await;
            if time::timeout(Duration::from_secs(27), child.wait())
                .await
                .is_err()
            {
                child.kill().await?;
            }
        }
        Ok(())
    }
}
