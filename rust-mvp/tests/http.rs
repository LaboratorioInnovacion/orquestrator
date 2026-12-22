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

    async fn request(&self, path: &str, value: Value) -> reqwest::Response {
        self.client
            .post(format!("{}{path}", self.base))
            .bearer_auth(&self.token)
            .json(&value)
            .send()
            .await
            .unwrap()
    }

    async fn post(&self, path: &str, value: Value) -> Value {
        self.request(path, value)
            .await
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

async fn wait_project(daemon: &Daemon, path: &str, ready: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..90 {
        let snapshot: Value = daemon.get(path).await.json().await.unwrap();
        if ready(&snapshot) {
            return snapshot;
        }
        tokio::time::sleep(Duration::from_millis(65)).await;
    }
    panic!(
        "El proyecto no alcanzó los estados esperados: {}",
        daemon.get(path).await.text().await.unwrap()
    );
}

#[tokio::test]
async fn project_dependencies_need_approval_and_corrections_preserve_attempts() {
    let directory = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(directory.path());
    let invalid = json!({"title":"Ciclo","objective":"Comprobar el plan","tasks":[
        {"key":"a","role":"executor","instruction":"A","depends_on":["b"]},
        {"key":"b","role":"executor","instruction":"B","depends_on":["a"]}
    ]});
    assert_eq!(
        daemon.request("/api/projects", invalid).await.status(),
        StatusCode::BAD_REQUEST
    );
    let project = daemon.post("/api/projects",json!({"title":"Informe","objective":"Armar un informe de ejemplo","tasks":[
        {"key":"fuentes","role":"researcher","instruction":"Reuní fuentes"},
        {"key":"inventario","role":"researcher","instruction":"Prepará el inventario"},
        {"key":"conclusiones","role":"reviewer","instruction":"Revisá las dos entregas", "depends_on":["fuentes","inventario"]}
    ]})).await;
    let path = format!("/api/projects/{}", project["id"].as_str().unwrap());
    let initial: Value = daemon.get(&path).await.json().await.unwrap();
    assert_eq!(initial["project"]["active"], false);
    assert_eq!(initial["tasks"][2]["state"], "waiting");
    assert_eq!(
        daemon
            .get("/api/sessions")
            .await
            .json::<Value>()
            .await
            .unwrap(),
        json!([])
    );

    daemon
        .post(&format!("{path}/active"), json!({"active":true}))
        .await;
    wait_project(&daemon, &path, |s| {
        s["tasks"][0]["state"] == "running" && s["tasks"][1]["state"] == "running"
    })
    .await;
    let review = wait_project(&daemon, &path, |s| {
        s["tasks"][0]["state"] == "review" && s["tasks"][1]["state"] == "review"
    })
    .await;
    assert_eq!(review["tasks"][2]["state"], "waiting");
    let source = review["tasks"][0]["runs"][0]["id"].as_str().unwrap();
    let inputs = review["tasks"][1]["runs"][0]["id"].as_str().unwrap();
    let source_review = format!("{path}/tasks/fuentes/review");
    let inputs_review = format!("{path}/tasks/inventario/review");
    daemon
        .post(&source_review, json!({"run":source,"decision":"approve"}))
        .await;
    assert_eq!(
        daemon
            .request(&source_review, json!({"run":source,"decision":"approve"}))
            .await
            .status(),
        StatusCode::CONFLICT
    );
    let input_run: Value = daemon
        .get(&format!("/api/runs/{inputs}"))
        .await
        .json()
        .await
        .unwrap();
    let hidden = format!(
        "/api/sessions/{}/runs",
        input_run["session"].as_str().unwrap()
    );
    assert_eq!(
        daemon
            .request(&hidden, json!({"prompt":"Intento ajeno al plan"}))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );

    daemon
        .post(&format!("{path}/active"), json!({"active":false}))
        .await;
    daemon
        .post(
            &inputs_review,
            json!({"run":inputs,"decision":"revise","note":"Agregá fechas."}),
        )
        .await;
    let paused: Value = daemon.get(&path).await.json().await.unwrap();
    assert_eq!(paused["tasks"][1]["runs"].as_array().unwrap().len(), 1);
    assert_eq!(paused["tasks"][2]["state"], "waiting");
    daemon
        .post(&format!("{path}/active"), json!({"active":true}))
        .await;
    let corrected = wait_project(&daemon, &path, |s| {
        s["tasks"][1]["state"] == "review" && s["tasks"][1]["runs"].as_array().unwrap().len() == 2
    })
    .await;
    let next = corrected["tasks"][1]["runs"][1]["id"].as_str().unwrap();
    let next_run: Value = daemon
        .get(&format!("/api/runs/{next}"))
        .await
        .json()
        .await
        .unwrap();
    assert!(
        next_run["prompt"]
            .as_str()
            .unwrap()
            .contains("Agregá fechas.")
    );
    assert_eq!(corrected["tasks"][1]["runs"][0]["decision"], "revise");
    assert_eq!(corrected["tasks"][2]["state"], "waiting");
    daemon
        .post(&inputs_review, json!({"run":next,"decision":"approve"}))
        .await;
    let dependent = wait_project(&daemon, &path, |s| s["tasks"][2]["state"] == "review").await;
    let finish = dependent["tasks"][2]["runs"][0]["id"].as_str().unwrap();
    let delivery: Value = daemon
        .get(&format!("/api/runs/{finish}"))
        .await
        .json()
        .await
        .unwrap();
    let prompt = delivery["prompt"].as_str().unwrap();
    assert!(
        prompt.contains("La tarea «fuentes» terminó.")
            && prompt.contains("La tarea «inventario» terminó.")
    );
    daemon
        .post(
            &format!("{path}/tasks/conclusiones/review"),
            json!({"run":finish,"decision":"approve"}),
        )
        .await;

    drop(daemon);
    let reopened = Daemon::start(directory.path());
    let saved: Value = reopened.get(&path).await.json().await.unwrap();
    assert!(
        saved["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|task| task["state"] == "approved")
    );
    assert_eq!(saved["tasks"][1]["runs"][0]["note"], "Agregá fechas.");
}

#[tokio::test]
async fn draft_can_be_reopened_edited_and_published_without_dispatching_tasks() {
    let directory = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(directory.path());
    let original = daemon
        .post(
            "/api/plan-drafts",
            json!({
                "title":"Informe nuevo", "objective":"Organizar un informe de ejemplo."
            }),
        )
        .await;
    let path = format!("/api/plan-drafts/{}", original["id"].as_str().unwrap());
    let publication = format!("{path}/publish");
    let planned = json!({
        "title":"Informe revisado", "objective":"Validar entregas.",
        "tasks":[{"key":"informe","role":"executor","instruction":"Prepará el resumen revisado."}]
    });
    assert_eq!(
        daemon.request(&publication, planned.clone()).await.status(),
        StatusCode::CONFLICT
    );
    let events = daemon
        .get(&format!(
            "/api/runs/{}/events",
            original["id"].as_str().unwrap()
        ))
        .await
        .text()
        .await
        .unwrap();
    assert!(events.contains("\"kind\":\"completed\""));
    assert_eq!(
        daemon
            .get("/api/projects")
            .await
            .json::<Value>()
            .await
            .unwrap(),
        json!([])
    );
    assert_eq!(
        daemon
            .get("/api/sessions")
            .await
            .json::<Value>()
            .await
            .unwrap(),
        json!([])
    );
    drop(daemon);

    let reopened = Daemon::start(directory.path());
    let draft: Value = reopened.get(&path).await.json().await.unwrap();
    assert_eq!(draft["state"], "completed");
    assert_eq!(draft["plan"]["title"], "Informe nuevo");
    assert_eq!(
        draft["plan"]["tasks"][2]["depends_on"],
        json!(["analizar", "criterios"])
    );
    let bad_edit = json!({
        "title":"Edición con ciclo", "objective":"Validar ciclos.",
        "tasks":[{"key":"loop","role":"executor","instruction":"Prueba de ciclo","depends_on":["loop"]}]
    });
    assert_eq!(
        reopened.request(&publication, bad_edit).await.status(),
        StatusCode::BAD_REQUEST
    );
    let (first, duplicate) = tokio::join!(
        reopened.post(&publication, planned.clone()),
        reopened.post(&publication, planned)
    );
    assert_eq!(first["id"], duplicate["id"]);
    assert_eq!(first["title"], "Informe revisado");
    let project_path = format!("/api/projects/{}", first["id"].as_str().unwrap());
    let project: Value = reopened.get(&project_path).await.json().await.unwrap();
    assert_eq!(project["project"]["active"], false);
    assert_eq!(
        project["tasks"][0]["instruction"],
        "Prepará el resumen revisado."
    );
    assert_eq!(project["tasks"][0]["runs"], json!([]));
    assert_eq!(
        reopened
            .get("/api/plan-drafts")
            .await
            .json::<Value>()
            .await
            .unwrap(),
        json!([])
    );

    reopened
        .post(&format!("{project_path}/active"), json!({"active":true}))
        .await;
    wait_project(&reopened, &project_path, |s| {
        s["tasks"][0]["state"] == "review"
    })
    .await;
}
