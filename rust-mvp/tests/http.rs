use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Daemon {
    child: Child,
    base: String,
    token: String,
    client: Client,
}

impl Daemon {
    fn start(data: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_orquestrator-rust"))
            .args(["--demo", "--no-browser", "--port", "0", "--data"])
            .arg(data)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut address = String::new();
        let mut token = String::new();
        stdout.read_line(&mut address).unwrap();
        stdout.read_line(&mut token).unwrap();
        Self {
            child,
            base: address.trim().strip_prefix("Panel: ").unwrap().to_owned(),
            token: token
                .trim()
                .strip_prefix("Token del panel: ")
                .unwrap()
                .to_owned(),
            client: Client::builder()
                .timeout(Duration::from_secs(5))
                .no_proxy()
                .build()
                .unwrap(),
        }
    }

    async fn get(&self, path: &str) -> reqwest::Response {
        self.client
            .get(format!("{}{path}", self.base))
            .bearer_auth(&self.token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
    }

    async fn post(&self, path: &str, value: Value) -> Value {
        self.client
            .post(format!("{}{path}", self.base))
            .bearer_auth(&self.token)
            .json(&value)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap()
    }

    async fn send(&self, path: &str, text: &str) -> String {
        self.post(path, json!({"prompt": text})).await["run"]
            .as_str()
            .unwrap()
            .to_owned()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[tokio::test]
async fn preserves_history_and_replays_events_after_restart() {
    let directory = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(directory.path());
    let guarded = daemon
        .client
        .get(format!("{}/api/sessions", daemon.base))
        .send()
        .await
        .unwrap();
    assert_eq!(guarded.status(), StatusCode::UNAUTHORIZED);
    let session = daemon
        .post("/api/sessions", json!({"title":"Persistencia"}))
        .await;
    let path = format!("/api/sessions/{}/runs", session["id"].as_str().unwrap());
    let complete = daemon.send(&path, "Una respuesta").await;
    let stream = daemon
        .get(&format!("/api/runs/{complete}/events"))
        .await
        .text()
        .await
        .unwrap();
    assert!(stream.contains("\"kind\":\"delta\"") && stream.contains("\"kind\":\"completed\""));
    let first_id = stream
        .lines()
        .find_map(|line| line.strip_prefix("id:"))
        .unwrap()
        .trim();
    let replay = daemon
        .get(&format!("/api/runs/{complete}/events?after={first_id}"))
        .await
        .text()
        .await
        .unwrap();
    assert!(!replay.contains("\"kind\":\"running\""));
    let cancelled = daemon.send(&path, "Cancelar esta ejecución").await;
    daemon
        .post(&format!("/api/runs/{cancelled}/cancel"), json!({}))
        .await;
    let stream = daemon
        .get(&format!("/api/runs/{cancelled}/events"))
        .await
        .text()
        .await
        .unwrap();
    assert!(stream.contains("\"kind\":\"cancelled\""));
    daemon.send(&path, "Interrumpir con reinicio").await;
    let token = daemon.token.clone();
    drop(daemon);
    let reopened = Daemon::start(directory.path());
    assert_eq!(reopened.token, token);
    let history: Value = reopened.get(&path).await.json().await.unwrap();
    assert_eq!(history[0]["state"], "completed");
    assert!(
        history[0]["answer"]
            .as_str()
            .unwrap()
            .contains("Una respuesta")
    );
    assert_eq!(history[1]["state"], "cancelled");
    assert_eq!(history[2]["state"], "interrupted");
}
