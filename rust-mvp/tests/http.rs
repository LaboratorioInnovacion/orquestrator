use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};

#[path = "fixtures/improvement_delivery.rs"]
mod improvement_delivery;

struct Daemon {
    child: Child,
    base: String,
    token: String,
    client: Client,
}

impl Daemon {
    fn start(data: &Path) -> Self {
        Self::start_with_profile(data, None)
    }

    fn start_with_profile(data: &Path, profile: Option<&Path>) -> Self {
        Self::start_mode(data, profile, true)
    }

    fn start_mode(data: &Path, profile: Option<&Path>, demo: bool) -> Self {
        Self::start_options(data, profile, demo, false)
    }

    fn start_options(data: &Path, profile: Option<&Path>, demo: bool, web_setup: bool) -> Self {
        Self::start_with_provider(
            data,
            profile,
            (!demo).then_some("http://127.0.0.1:1"),
            web_setup,
        )
    }

    fn start_with_provider(
        data: &Path,
        profile: Option<&Path>,
        provider: Option<&str>,
        web_setup: bool,
    ) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_orquestrator-rust"));
        if let Some(url) = provider {
            command.args(["--opencode-url", url]);
        } else {
            command.arg("--demo");
        }
        if let Some(profile) = profile {
            command.arg("--profile").arg(profile);
        }
        if web_setup {
            command.arg("--web-setup");
        }
        Self::start_command(data, command)
    }

    fn start_command(data: &Path, mut command: Command) -> Self {
        let mut child = command
            .args(["--no-browser", "--port", "0", "--data"])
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
async fn web_password_setup_login_and_logout_preserve_existing_api_access() {
    let directory = tempfile::tempdir().unwrap();
    let daemon = Daemon::start_options(directory.path(), None, true, true);
    let code_path = directory.path().join("web-setup-code");
    let code = std::fs::read_to_string(&code_path).unwrap();
    let username = "test-user";
    let password = "sample-passphrase-for-test";
    let credentials = json!({"username":username,"password":password});
    let endpoint = |daemon: &Daemon, route: &str| format!("{}/web-auth/{route}", daemon.base);
    let request = |daemon: &Daemon, route: &str, body: Value| {
        daemon.client.post(endpoint(daemon, route)).json(&body)
    };
    let setup = request(
        &daemon,
        "setup",
        json!({
            "username": username, "password": password, "code": code
        }),
    )
    .send()
    .await
    .unwrap();
    assert_eq!(setup.status(), StatusCode::OK);
    let header = setup.headers()["set-cookie"].to_str().unwrap();
    assert!(header.contains("Secure; HttpOnly; SameSite=Strict"));
    let cookie = header.split(';').next().unwrap().to_owned();
    assert!(!code_path.exists());
    let stored = std::fs::read_to_string(directory.path().join("web-account.json")).unwrap();
    assert!(stored.contains("$argon2id$") && !stored.contains(password));

    let protected = || daemon.client.get(format!("{}/api/settings", daemon.base));
    assert_eq!(
        protected().send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        protected()
            .header("Cookie", &cookie)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        protected()
            .header("Cookie", &cookie)
            .header("Sec-Fetch-Site", "same-site")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        request(
            &daemon,
            "setup",
            json!({"username":username,"password":password,"code":code})
        )
        .send()
        .await
        .unwrap()
        .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        request(&daemon, "logout", json!({}))
            .header("Cookie", &cookie)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        protected()
            .header("Cookie", &cookie)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    daemon.get("/api/settings").await;
    drop(daemon);

    let daemon = Daemon::start(directory.path());
    let failure = request(
        &daemon,
        "login",
        json!({"username":username,"password":"incorrecta"}),
    )
    .send()
    .await
    .unwrap();
    assert_eq!(failure.status(), StatusCode::UNAUTHORIZED);
    let correct = request(&daemon, "login", credentials).send().await.unwrap();
    assert_eq!(correct.status(), StatusCode::OK);
    assert!(correct.headers().contains_key("set-cookie"));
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
    let active_list: Value = daemon.get("/api/sessions").await.json().await.unwrap();
    assert_eq!(active_list[0]["last_run"], complete);
    assert_eq!(active_list[0]["last_state"], "running");
    let stream = daemon
        .get(&format!("/api/runs/{complete}/events"))
        .await
        .text()
        .await
        .unwrap();
    assert!(stream.contains("\"kind\":\"delta\"") && stream.contains("\"kind\":\"completed\""));
    let updated_list: Value = daemon.get("/api/sessions").await.json().await.unwrap();
    assert_eq!(updated_list[0]["last_state"], "completed");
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
    let reopened_list: Value = reopened.get("/api/sessions").await.json().await.unwrap();
    assert_eq!(reopened_list[0]["last_run"], history[2]["id"]);
    assert_eq!(reopened_list[0]["last_state"], "interrupted");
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

#[tokio::test]
async fn server_inventory_persists_and_restricts_bastions_to_a_single_hop() {
    let directory = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(directory.path());
    let discovery = json!({"host":"192.0.2.20","port":22});
    let without_token = daemon
        .client
        .post(format!("{}/api/servers/discover-key", daemon.base))
        .json(&discovery)
        .send()
        .await
        .unwrap();
    assert_eq!(without_token.status(), StatusCode::UNAUTHORIZED);
    let candidate = daemon.post("/api/servers/discover-key", discovery).await;
    assert_eq!(candidate["demo"], true);
    assert!(
        candidate["fingerprint"]
            .as_str()
            .unwrap()
            .starts_with("SHA256:")
    );
    assert_eq!(
        daemon
            .get("/api/servers")
            .await
            .json::<Value>()
            .await
            .unwrap(),
        json!([])
    );
    let body = json!({"name":"Principal","host":"192.0.2.20","username":"ubuntu","port":22,
        "host_key":"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITestFixtureOnly000000000000000000000000"});
    let first = daemon.post("/api/servers", body.clone()).await;
    let mut second_body = body.clone();
    second_body["name"] = json!("Interno");
    second_body["host"] = json!("2001:db8::42");
    second_body["jump"] = first["id"].clone();
    let second = daemon.post("/api/servers", second_body.clone()).await;
    let first_path = format!("/api/servers/{}", first["id"].as_str().unwrap());
    let second_path = format!("/api/servers/{}", second["id"].as_str().unwrap());
    let mut malformed = body.clone();
    malformed["host"] = json!("example.com\nProxyCommand unexpected");
    assert_eq!(
        daemon.request("/api/servers", malformed).await.status(),
        StatusCode::BAD_REQUEST
    );
    let mut nested = second_body;
    nested["jump"] = second["id"].clone();
    assert_eq!(
        daemon.request(&first_path, nested).await.status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        daemon
            .client
            .delete(format!("{}{first_path}", daemon.base))
            .bearer_auth(&daemon.token)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    let probe = daemon.post(&format!("{second_path}/test"), json!({})).await;
    assert_eq!(probe["last_test"], "demo");
    assert!(probe["tested_at"].is_string());
    let patches = format!("{second_path}/patches");
    assert_eq!(
        daemon.get(&patches).await.json::<Value>().await.unwrap(),
        Value::Null
    );
    let report = daemon.post(&patches, json!({})).await;
    assert_eq!(report["demo"], true);
    assert_eq!(report["inventory"]["packages"][0]["package"], "openssl");
    assert_eq!(
        daemon
            .request(&patches, json!({"password":"invalid-with-jump"}))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    drop(daemon);

    let reopened = Daemon::start(directory.path());
    let listed: Value = reopened.get("/api/servers").await.json().await.unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 2);
    assert_eq!(listed[0], probe);
    assert_eq!(
        reopened.get(&patches).await.json::<Value>().await.unwrap(),
        report
    );
    reopened.post(&first_path, body).await;
    assert_eq!(
        reopened.get(&patches).await.json::<Value>().await.unwrap(),
        Value::Null
    );
    let listed: Value = reopened.get("/api/servers").await.json().await.unwrap();
    assert!(listed[0]["last_test"].is_null());
    assert_eq!(listed[0]["jump"], first["id"]);
}

#[tokio::test]
async fn session_summary_preserves_origin_and_stays_in_its_selected_project() {
    let directory = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(directory.path());
    let plan = json!({"title":"Laboratorio","objective":"Documentar Caléndula","tasks":[
        {"key":"informe","role":"researcher","instruction":"Documentá Caléndula."}
    ]});
    let first = daemon.post("/api/projects", plan.clone()).await;
    let second = daemon.post("/api/projects", plan).await;
    let session = daemon
        .post("/api/sessions", json!({"title":"Reunión de inventario"}))
        .await;
    let chat = format!("/api/sessions/{}", session["id"].as_str().unwrap());
    let path = format!("{chat}/summary");
    let first_memory = format!("/api/projects/{}/memory", first["id"].as_str().unwrap());
    let second_memory = format!("/api/projects/{}/memory", second["id"].as_str().unwrap());
    let msg = daemon
        .send(
            &format!("{chat}/runs"),
            "TranscripcionPrivada sin guardar en memoria",
        )
        .await;
    daemon
        .get(&format!("/api/runs/{msg}/events"))
        .await
        .text()
        .await
        .unwrap();
    let auth = daemon
        .client
        .get(format!("{}{path}", daemon.base))
        .send()
        .await
        .unwrap();
    assert_eq!(auth.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        daemon.get(&path).await.json::<Value>().await.unwrap(),
        Value::Null
    );

    let input = json!({"project":first["id"],"title":"Inventario Caléndula","content":"Catalogar bibliografía. token=valor-privado-local"});
    let preview = daemon.post(&format!("{path}/preview"), input.clone()).await;
    assert_eq!(preview["redactions"], 1);
    assert_eq!(
        daemon.get(&path).await.json::<Value>().await.unwrap(),
        Value::Null
    );
    let (saved, repeated) =
        tokio::join!(daemon.post(&path, input.clone()), daemon.post(&path, input));
    assert_eq!(saved, repeated);
    assert!(saved["content"].as_str().unwrap().contains("[REDACTADO]"));
    let hits: Value = daemon
        .get(&format!("{first_memory}?q=calendula"))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(hits.as_array().unwrap().len(), 1);
    let id = hits[0]["id"].as_str().unwrap();
    let detail: Value = daemon
        .get(&format!("{first_memory}/{id}"))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(detail["source"], session);
    assert_eq!(detail["kind"], "handoff");
    assert_eq!(
        daemon
            .get(&format!("{first_memory}?q=TranscripcionPrivada"))
            .await
            .json::<Value>()
            .await
            .unwrap(),
        json!([])
    );
    assert_eq!(
        daemon
            .get(&format!("{second_memory}?q=calendula"))
            .await
            .json::<Value>()
            .await
            .unwrap(),
        json!([])
    );

    let amended = json!({"project":second["id"],"title":"Acta Jazmín","content":"Ordenar el material nuevo."});
    daemon.post(&path, amended.clone()).await;
    drop(daemon);
    let reopened = Daemon::start(directory.path());
    assert_eq!(
        reopened.get(&path).await.json::<Value>().await.unwrap(),
        amended
    );
    assert_eq!(
        reopened
            .get(&first_memory)
            .await
            .json::<Value>()
            .await
            .unwrap(),
        json!([])
    );
    assert_eq!(
        reopened
            .get(&format!("{second_memory}?q=calendula"))
            .await
            .json::<Value>()
            .await
            .unwrap(),
        json!([])
    );
    let moved: Value = reopened
        .get(&format!("{second_memory}?q=jazmin"))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(moved[0]["id"], id);
    let deleted = reopened
        .client
        .delete(format!("{}{path}", reopened.base))
        .bearer_auth(&reopened.token)
        .send()
        .await
        .unwrap();
    assert!(deleted.status().is_success());
    assert_eq!(
        reopened.get(&path).await.json::<Value>().await.unwrap(),
        Value::Null
    );
    assert_eq!(
        reopened
            .get(&second_memory)
            .await
            .json::<Value>()
            .await
            .unwrap(),
        json!([])
    );
    let history: Value = reopened
        .get(&format!("{chat}/runs"))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(history[0]["id"], msg);
}

#[tokio::test]
async fn chat_folders_migrate_legacy_sessions_without_backfill() {
    let temp = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(temp.path());
    let title = temp.path().to_str().unwrap();
    let legacy = daemon.post("/api/sessions", json!({"title":title})).await;
    drop(daemon);
    // Recreate the pre-feature schema in the disposable database.
    rusqlite::Connection::open(temp.path().join("chat.sqlite"))
        .unwrap()
        .execute("DROP TABLE chat_folders", [])
        .unwrap();
    let daemon = Daemon::start(temp.path());
    let bound = daemon
        .post(
            "/api/sessions",
            json!({"title":title,"directory":temp.path()}),
        )
        .await;
    assert!(bound.get("directory").is_some());
    let listed: Vec<Value> = daemon.get("/api/sessions").await.json().await.unwrap();
    assert_eq!(listed.len(), 2);
    let original = listed
        .iter()
        .find(|chat| chat["id"] == legacy["id"])
        .unwrap();
    assert!(original.get("directory").is_none());
}

#[tokio::test]
async fn chat_project_context_and_model_are_scoped_after_reopening() {
    use axum::{
        Json, Router,
        routing::{get, post},
    };

    let (capture, mut captured) = tokio::sync::mpsc::unbounded_channel::<Value>();
    let provider = Router::new()
        .route(
            "/provider",
            get(|| async {
                let model = |id| json!({
                    "id":id,"capabilities":{"input":{"text":true},"output":{"text":true}}
                });
                Json(json!({"connected":["openai","other"],"all":[
                    {"id":"openai","models":{"test-model":model("test-model"),"chat-model":model("chat-model")}},
                    {"id":"other","models":{"other-model":model("other-model")}}
                ]}))
            }),
        )
        .route(
            "/session",
            post(|Json(body): Json<Value>| async move {
                Json(json!({"id":"mock-session","permission":body["permission"]}))
            }),
        )
        .route(
            "/session/{id}",
            axum::routing::delete(|| async { Json(true) }),
        )
        .route(
            "/session/{id}/message",
            post(move |Json(body): Json<Value>| async move {
                capture.send(body).unwrap();
                Json(json!({"parts":[{"type":"text","text":"Provider reply"}]}))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let stub = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
    let directory = tempfile::tempdir().unwrap();
    let workspace = directory.path().join("work folder");
    std::fs::create_dir(&workspace).unwrap();
    let workspace = workspace.canonicalize().unwrap();
    let daemon = Daemon::start_with_provider(directory.path(), None, Some(&url), false);
    daemon
        .post("/api/model", json!({"model":"test-model"}))
        .await;

    let plan = json!({"title":"Same project name","objective":"Verify identity","tasks":[
        {"key":"check","role":"researcher","instruction":"Check project context."}
    ]});
    let a = daemon.post("/api/projects", plan.clone()).await["id"].clone();
    let b = daemon.post("/api/projects", plan.clone()).await["id"].clone();
    let empty = daemon.post("/api/projects", plan).await["id"].clone();
    let chat_path = |chat: &Value| format!("/api/sessions/{}", chat["id"].as_str().unwrap());
    let a_old = daemon
        .post("/api/sessions", json!({"title":"Old summary source"}))
        .await;
    let legacy = daemon
        .post("/api/sessions", json!({"title":"Legacy summary source"}))
        .await;
    let b_source = daemon
        .post("/api/sessions", json!({"title":"B source","project_id":b}))
        .await;
    let legacy_summary = format!("{}/summary", chat_path(&legacy));
    let b_summary = format!("{}/summary", chat_path(&b_source));
    let a_content = "Decision: A uses SQLite.\nNext: A tests storage.";
    let b_content = "Decision: B keeps CSV.\nNext: B imports data.";
    daemon
        .post(
            &format!("{}/summary", chat_path(&a_old)),
            json!({"project":a,"title":"Obsolete A","content":"Old note"}),
        )
        .await;
    daemon
        .post(
            &legacy_summary,
            json!({"project":a,"title":"Current A","content":a_content}),
        )
        .await;
    daemon
        .post(
            &b_summary,
            json!({"project":b,"title":"Current B","content":b_content}),
        )
        .await;

    let misplaced = json!({"project":a,"title":"Wrong project","content":b_content});
    for path in [b_summary.clone(), format!("{b_summary}/preview")] {
        assert_eq!(
            daemon.request(&path, misplaced.clone()).await.status(),
            StatusCode::BAD_REQUEST
        );
    }
    let invalid = daemon
        .request(
            "/api/sessions",
            json!({"title":"Not created","project_id":"Same project name"}),
        )
        .await;
    assert_eq!(invalid.status(), StatusCode::NOT_FOUND);

    let a_first = daemon
        .post(
            "/api/sessions",
            json!({"title":"A first","project_id":a,"directory":workspace}),
        )
        .await;
    let a_repeat = daemon
        .post(
            "/api/sessions",
            json!({"title":"A again","project_id":a,"directory":workspace.join(".")}),
        )
        .await;
    let b_first = daemon
        .post(
            "/api/sessions",
            json!({"title":"B first","project_id":b,"directory":workspace}),
        )
        .await;
    let empty_chat = daemon
        .post("/api/sessions", json!({"title":"Empty","project_id":empty}))
        .await;
    let a_first_path = chat_path(&a_first);
    let model_path = format!("{a_first_path}/model");
    assert_eq!(
        daemon
            .client
            .post(format!("{}{model_path}", daemon.base))
            .json(&json!({"model":"chat-model"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        daemon
            .request(&model_path, json!({"model":"other-model"}))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        daemon
            .post(&model_path, json!({"model":"chat-model"}))
            .await,
        json!({"selected":"chat-model"})
    );
    assert_eq!(
        daemon
            .get("/api/settings")
            .await
            .json::<Value>()
            .await
            .unwrap()["selected"],
        "test-model"
    );
    assert_eq!(a_first["project_id"], a);
    assert_ne!(a_first["id"], a_repeat["id"]);
    assert!(legacy.get("directory").is_none());
    assert!(legacy.get("project_id").is_none());
    assert_eq!(
        daemon
            .client
            .get(format!("{}{a_first_path}/context", daemon.base))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let current = |context: &Value, project: &Value, title: &str, content: &str| {
        assert_eq!(context["project_id"], *project);
        assert_eq!(context["summary"]["title"], title);
        assert_eq!(context["summary"]["content"], content);
    };
    for (chat, project, title, content, prompt) in [
        (&a_first, &a, "Current A", a_content, "What comes next?"),
        (
            &a_repeat,
            &a,
            "Current A",
            a_content,
            "Another chat's prompt",
        ),
        (&b_first, &b, "Current B", b_content, "What comes next?"),
        (&empty_chat, &empty, "", "", "What comes next?"),
        (&legacy, &Value::Null, "", "", "What comes next?"),
    ] {
        let model = if chat == &a_first {
            "chat-model"
        } else {
            "test-model"
        };
        let chat = chat_path(chat);
        let context: Value = daemon
            .get(&format!("{chat}/context"))
            .await
            .json()
            .await
            .unwrap();
        let run = daemon
            .post(&format!("{chat}/runs"), json!({"prompt":prompt}))
            .await;
        let payload = tokio::time::timeout(Duration::from_secs(5), captured.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            payload["model"],
            json!({"providerID":"openai","modelID":model})
        );
        let messages: Value =
            serde_json::from_str(payload["parts"][0]["text"].as_str().unwrap()).unwrap();
        if !content.is_empty() {
            current(&context, project, title, content);
            assert_eq!(run["project_context"], context);
            assert_eq!(
                messages,
                json!([{"project_context":context},{"role":"user","content":prompt}])
            );
            let system = payload["system"].as_str().unwrap();
            assert!(system.contains("project_context"));
            assert!(!system.contains(content));
        } else {
            assert_eq!(messages, json!([{"role":"user","content":prompt}]));
            if project.is_null() {
                assert!(context.is_null());
                assert!(run.get("project_context").is_none());
            } else {
                assert_eq!(
                    context,
                    json!({"project_id":project,"project_title":"Same project name","summary":null})
                );
                assert_eq!(run["project_context"], context);
            }
        }
        let run_id = run["run"].as_str().unwrap();
        assert!(
            daemon
                .get(&format!("/api/runs/{run_id}/events"))
                .await
                .text()
                .await
                .unwrap()
                .contains("Provider reply")
        );
    }
    assert_eq!(
        daemon
            .get(&format!("{a_first_path}/summary"))
            .await
            .json::<Value>()
            .await
            .unwrap(),
        Value::Null
    );
    assert!(
        !daemon
            .get("/api/sessions")
            .await
            .json::<Vec<Value>>()
            .await
            .unwrap()
            .iter()
            .any(|chat| chat["title"] == "Not created")
    );
    drop(daemon);

    let reopened = Daemon::start_with_provider(directory.path(), None, Some(&url), false);
    assert_eq!(
        reopened
            .get(&model_path)
            .await
            .json::<Value>()
            .await
            .unwrap(),
        json!({"selected":"chat-model"})
    );
    let other_path = chat_path(&a_repeat);
    assert_eq!(
        reopened
            .get(&format!("{other_path}/model"))
            .await
            .json::<Value>()
            .await
            .unwrap(),
        json!({"selected":null})
    );
    let sessions: Vec<Value> = reopened.get("/api/sessions").await.json().await.unwrap();
    for chat in [&a_first, &a_repeat, &b_first] {
        let listed = sessions
            .iter()
            .find(|item| item["id"] == chat["id"])
            .unwrap();
        assert_eq!(listed["directory"], json!(workspace));
    }
    for (chat, prompt) in [
        (&a_first, "What comes next?"),
        (&a_repeat, "Another chat's prompt"),
    ] {
        let history: Vec<Value> = reopened
            .get(&format!("{}/runs", chat_path(chat)))
            .await
            .json()
            .await
            .unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0]["prompt"], prompt);
    }
    assert_eq!(
        sessions
            .iter()
            .find(|chat| chat["id"] == a_first["id"])
            .unwrap()["project_id"],
        a
    );
    let revised_content = "Decision: A still uses SQLite.\nNext: A tests recovery.";
    reopened
        .post(
            &format!("{a_first_path}/summary"),
            json!({"project":a,"title":"Revised A","content":revised_content}),
        )
        .await;
    let context: Value = reopened
        .get(&format!("{a_first_path}/context"))
        .await
        .json()
        .await
        .unwrap();
    current(&context, &a, "Revised A", revised_content);
    let run = reopened
        .post(
            &format!("{a_first_path}/runs"),
            json!({"prompt":"Any updates?"}),
        )
        .await;
    let payload = tokio::time::timeout(Duration::from_secs(5), captured.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        payload["model"],
        json!({"providerID":"openai","modelID":"chat-model"})
    );
    let messages: Value =
        serde_json::from_str(payload["parts"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(run["project_context"], context);
    assert_eq!(
        messages,
        json!([
            {"project_context":context},
            {"role":"user","content":"What comes next?"},
            {"role":"assistant","content":"Provider reply"},
            {"role":"user","content":"Any updates?"}
        ])
    );
    stub.abort();
}

#[tokio::test]
async fn demo_rejects_model_and_account_changes() {
    let directory = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(directory.path());
    let chat = daemon
        .post("/api/sessions", json!({"title":"Demo chat"}))
        .await;
    let id = chat["id"].as_str().unwrap();
    assert_eq!(
        daemon
            .request(
                &format!("/api/sessions/{id}/model"),
                json!({"model":"demo"})
            )
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        daemon
            .request("/api/codex/device", json!({}))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn memory_is_redacted_indexed_and_scoped_and_profiles_remain_versioned() {
    let directory = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(directory.path());
    let project_shape = json!({"title":"Memoria de laboratorio","objective":"Documentar el inventario Mercurio","tasks":[
        {"key":"resumen","role":"researcher","instruction":"Describí el inventario Mercurio."}
    ]});
    let first = daemon.post("/api/projects", project_shape.clone()).await;
    let second = daemon.post("/api/projects", project_shape.clone()).await;
    let path = format!("/api/projects/{}", first["id"].as_str().unwrap());
    let other = format!("/api/projects/{}", second["id"].as_str().unwrap());
    let base = format!("{path}/memory");
    let input = json!({"kind":"fact","title":"Inventario Mercurio","content":"El informe utiliza el catálogo de 37 piezas. ORCHESTRATOR_TOKEN=demo-literal-oculto","tags":["catalogo","sk-000000000000000000"]});
    let preview = daemon.post(&format!("{base}/preview"), input.clone()).await;
    assert_eq!(preview["redactions"], 2);
    assert!(!preview.to_string().contains("demo-literal-oculto"));
    let item = daemon.post(&base, input).await;
    assert!(!item.to_string().contains("demo-literal-oculto"));
    assert_eq!(item["tags"][1], "[REDACTADO]");
    let id = item["id"].as_str().unwrap();
    let hits: Value = daemon
        .get(&format!("{base}?q=catalogo"))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(hits[0]["id"], id);
    assert!(hits[0].get("content").is_none());
    assert_eq!(
        daemon
            .get(&format!("{base}?q=literal"))
            .await
            .json::<Value>()
            .await
            .unwrap(),
        json!([])
    );
    assert_eq!(
        daemon
            .get(&format!("{other}/memory?q=Mercurio"))
            .await
            .json::<Value>()
            .await
            .unwrap(),
        json!([])
    );
    let foreign = daemon
        .client
        .get(format!("{}{other}/memory/{id}", daemon.base))
        .bearer_auth(&daemon.token)
        .send()
        .await
        .unwrap();
    assert_eq!(foreign.status(), StatusCode::NOT_FOUND);

    daemon
        .post(&format!("{path}/active"), json!({"active":true}))
        .await;
    daemon
        .post(&format!("{other}/active"), json!({"active":true}))
        .await;
    let a = wait_project(&daemon, &path, |entry| {
        entry["tasks"][0]["state"] == "review"
    })
    .await;
    let b = wait_project(&daemon, &other, |entry| {
        entry["tasks"][0]["state"] == "review"
    })
    .await;
    let run = a["tasks"][0]["runs"][0]["id"].as_str().unwrap();
    let foreign_run = b["tasks"][0]["runs"][0]["id"].as_str().unwrap();
    let snapshot: Value = daemon
        .get(&format!("/api/runs/{run}/profile"))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(snapshot["version"], "1.0.0");
    assert_eq!(snapshot["hash"].as_str().unwrap().len(), 64);
    assert_eq!(snapshot["memory_ids"], json!([id]));
    let foreign_snapshot: Value = daemon
        .get(&format!("/api/runs/{foreign_run}/profile"))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(foreign_snapshot["memory_ids"], json!([]));
    let detail: Value = daemon
        .get(&format!("/api/runs/{run}"))
        .await
        .json()
        .await
        .unwrap();
    assert!(
        detail["prompt"]
            .as_str()
            .unwrap()
            .contains("catálogo de 37 piezas")
    );

    let edit=daemon.post(&format!("{base}/{id}"),json!({"kind":"decision","title":"Inventario Mercurio","content":"La entrega usa un listado revisado.","tags":[]})).await;
    assert_eq!(edit["kind"], "decision");
    assert_eq!(
        daemon
            .get(&format!("{base}?q=catalogo"))
            .await
            .json::<Value>()
            .await
            .unwrap(),
        json!([])
    );
    assert_eq!(
        daemon
            .get(&format!("{base}?q=revisado"))
            .await
            .json::<Value>()
            .await
            .unwrap()[0]["id"],
        id
    );

    let profile = directory.path().join("perfil.toml");
    std::fs::write(&profile,"name = \"lector-proyecto\"\nversion = \"2.0.0\"\nmission = \"Revisá la documentación.\"\n[memory]\nread = false\nmax_observations = 2\n").unwrap();
    drop(daemon);
    let reopened = Daemon::start_with_profile(directory.path(), Some(&profile));
    let prior: Value = reopened
        .get(&format!("/api/runs/{run}/profile"))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(prior, snapshot);
    let old = a["tasks"][0]["runs"][0]["id"].as_str().unwrap();
    reopened
        .post(
            &format!("{path}/tasks/resumen/review"),
            json!({"run":old,"decision":"revise","note":"Revisá el resultado."}),
        )
        .await;
    let next = wait_project(&reopened, &path, |entry| {
        entry["tasks"][0]["state"] == "review"
            && entry["tasks"][0]["runs"].as_array().unwrap().len() == 2
    })
    .await;
    let next_run = next["tasks"][0]["runs"][1]["id"].as_str().unwrap();
    let current: Value = reopened
        .get(&format!("/api/runs/{next_run}/profile"))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(current["version"], "2.0.0");
    assert_eq!(current["memory_ids"], json!([]));

    let deleted = reopened
        .client
        .delete(format!("{}{base}/{id}", reopened.base))
        .bearer_auth(&reopened.token)
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status(), StatusCode::OK);
    assert_eq!(
        reopened
            .get(&format!("{base}?q=revisado"))
            .await
            .json::<Value>()
            .await
            .unwrap(),
        json!([])
    );
}

#[tokio::test]
async fn chat_images_are_authenticated_validated_and_persist_with_the_turn() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let directory = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(directory.path());
    let chat = daemon
        .post("/api/sessions", json!({"title":"Capturas"}))
        .await;
    let runs = format!("/api/sessions/{}/runs", chat["id"].as_str().unwrap());
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jLZkAAAAASUVORK5CYII=";
    let invalid = daemon
        .request(
            &runs,
            json!({"prompt":"", "images":[
                {"mime":"image/svg+xml","base64":png}
            ]}),
        )
        .await;
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
    let valid = daemon
        .post(
            &runs,
            json!({"prompt":"", "images":[
                {"mime":"image/png","base64":png}
            ]}),
        )
        .await;
    let run = valid["run"].as_str().unwrap();
    let image = format!("/api/runs/{run}/images/0");
    let denied = daemon
        .client
        .get(format!("{}{image}", daemon.base))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
    drop(daemon);
    let daemon = Daemon::start(directory.path());
    let history = daemon.get(&runs).await.json::<Value>().await.unwrap();
    assert_eq!(history.as_array().unwrap().len(), 1);
    assert_eq!(history[0]["image_count"], 1);
    let restored = daemon.get(&image).await;
    assert_eq!(restored.headers()["content-type"], "image/png");
    assert_eq!(restored.headers()["cache-control"], "no-store");
    assert_eq!(
        restored.bytes().await.unwrap().as_ref(),
        STANDARD.decode(png).unwrap()
    );
}

#[tokio::test]
async fn linked_chat_patch_reports_stay_with_the_confirmed_server_and_survive_restart() {
    let directory = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(directory.path());
    let mut input = json!({"name":"Primero","host":"192.0.2.11","username":"ubuntu","port":22,
        "host_key":"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITestFixtureOnly000000000000000000000000"});
    let first = daemon.post("/api/servers", input.clone()).await;
    input["name"] = json!("Segundo");
    input["host"] = json!("192.0.2.12");
    let second = daemon.post("/api/servers", input.clone()).await;
    let session_a = daemon
        .post(
            "/api/sessions",
            json!({"title":"Chat A","server_id":first["id"]}),
        )
        .await;
    let session_b = daemon
        .post(
            "/api/sessions",
            json!({"title":"Chat B","server_id":second["id"]}),
        )
        .await;
    let path_a = format!("/api/sessions/{}", session_a["id"].as_str().unwrap());
    let path_b = format!("/api/sessions/{}", session_b["id"].as_str().unwrap());
    let target_a: Value = daemon
        .get(&format!("{path_a}/server"))
        .await
        .json()
        .await
        .unwrap();
    let target_b: Value = daemon
        .get(&format!("{path_b}/server"))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(target_a["host"], "192.0.2.11");
    assert_eq!(target_b["host"], "192.0.2.12");
    assert_eq!(
        daemon
            .request(
                &format!("{path_a}/patches"),
                json!({"revision":target_b["revision"]})
            )
            .await
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        daemon
            .request(
                &format!("{path_a}/patches"),
                json!({"revision":target_a["revision"],"server_id":second["id"]})
            )
            .await
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let action_a = daemon.post(&format!("{path_a}/patches"), json!({
        "revision":target_a["revision"],"password":"unused-demo-password","prompt":"Revisá si hay parches."
    })).await;
    let action_b = daemon
        .post(
            &format!("{path_b}/patches"),
            json!({"revision":target_b["revision"]}),
        )
        .await;
    assert_ne!(action_a["run"], action_b["run"]);
    drop(daemon);
    let daemon = Daemon::start(directory.path());
    let saved: Value = daemon.get("/api/sessions").await.json().await.unwrap();
    assert_eq!(saved[0]["server_id"], second["id"]);
    assert_eq!(saved[1]["server_id"], first["id"]);
    let first_history: Value = daemon
        .get(&format!("{path_a}/runs"))
        .await
        .json()
        .await
        .unwrap();
    let second_history: Value = daemon
        .get(&format!("{path_b}/runs"))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(first_history[0]["prompt"], "Revisá si hay parches.");
    assert_eq!(first_history[0]["patches"]["target"]["name"], "Primero");
    assert_eq!(second_history[0]["patches"]["target"]["name"], "Segundo");
    assert!(!first_history.to_string().contains("unused-demo-password"));
    let server_b = second["id"].as_str().unwrap();
    input["host"] = json!("192.0.2.13");
    daemon
        .post(&format!("/api/servers/{server_b}"), input)
        .await;
    assert_eq!(
        daemon
            .request(
                &format!("{path_b}/patches"),
                json!({"revision":target_b["revision"]})
            )
            .await
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        daemon
            .client
            .delete(format!("{}/api/servers/{server_b}", daemon.base))
            .bearer_auth(&daemon.token)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        daemon
            .get(&format!("{path_b}/server"))
            .await
            .json::<Value>()
            .await
            .unwrap(),
        Value::Null
    );
    assert_eq!(
        daemon
            .get(&format!("{path_b}/runs"))
            .await
            .json::<Value>()
            .await
            .unwrap(),
        second_history
    );
}

#[tokio::test]
async fn clone_requires_a_linked_chat_and_an_approved_git_target() {
    let directory = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(directory.path());
    let ssh = daemon.post("/api/servers", json!({
        "name":"VPS Git", "host":"192.0.2.11", "port":22, "username":"ubuntu",
        "host_key":"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITestFixtureOnly000000000000000000000000"
    })).await;
    let session = daemon
        .post(
            "/api/sessions",
            json!({"title":"Git","server_id":ssh["id"]}),
        )
        .await;
    let path = format!("/api/sessions/{}", session["id"].as_str().unwrap());
    let target: Value = daemon
        .get(&format!("{path}/server"))
        .await
        .json()
        .await
        .unwrap();
    let options = daemon
        .post(
            &format!("{path}/git-clone/propose"),
            json!({
                "repository":"https://github.com/LaboratorioInnovacion/paratodo",
                "instruction":"Cloná el repositorio en la rama main"
            }),
        )
        .await;
    assert_eq!(
        options["repository"],
        "https://github.com/LaboratorioInnovacion/paratodo.git"
    );
    assert_eq!(options["folder"], "paratodo");
    for (key, value) in [
        ("folder", "../existing"),
        ("branch", "-c core.hooksPath=another"),
        ("repository", "https://github.com@host.invalid/owner/repo"),
    ] {
        let mut altered = options.clone();
        altered[key] = json!(value);
        let rejected = daemon
            .request(
                &format!("{path}/git-clone"),
                json!({
                    "revision":target["revision"], "options":altered
                }),
            )
            .await;
        assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);
    }
    assert_eq!(
        daemon
            .request(
                &format!("{path}/git-clone"),
                json!({
                    "revision":"stale","options":options
                })
            )
            .await
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        daemon
            .get(&format!("{path}/runs"))
            .await
            .json::<Value>()
            .await
            .unwrap(),
        json!([])
    );
    let result = daemon
        .post(
            &format!("{path}/git-clone"),
            json!({
                "revision":target["revision"],"options":options,"password":"unused-demo-secret"
            }),
        )
        .await;
    assert_eq!(result["succeeded"], true);
    drop(daemon);
    let daemon = Daemon::start(directory.path());
    let history: Value = daemon
        .get(&format!("{path}/runs"))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(history[0]["model"], "ssh-git");
    assert!(
        history[0]["prompt"]
            .as_str()
            .unwrap()
            .contains("~/orquestrator-repos/paratodo")
    );
    assert!(!history.to_string().contains("unused-demo-secret"));
}

#[cfg(unix)]
#[tokio::test]
async fn chat_folders_keep_exact_ssh_ids_and_only_open_the_reviewed_directory() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = tempfile::tempdir().unwrap();
    let marker = fixture.path().join("ssh-called");
    let remote = fixture
        .path()
        .canonicalize()
        .unwrap()
        .join("project 'with spaces'");
    std::fs::create_dir(&remote).unwrap();
    std::fs::write(remote.join("from-editor.txt"), "fixture\n").unwrap();
    let stub = fixture.path().join("ssh");
    std::fs::write(
        &stub,
        r#"#!/bin/sh
test "$#" -eq 5 && test "$1" = -F && test "$2" = ssh_config &&
test "$3" = -T && test "$4" = orq-target && test "$5" = "/usr/bin/python3 -I -" || exit 2
grep -q '^  StrictHostKeyChecking yes$' ssh_config || exit 2
grep -q '^  HostName a.example.test$' ssh_config || exit 2
touch "$ORQ_SSH_FIXTURE_MARKER"
exec python3 -I -
"#,
    )
    .unwrap();
    std::fs::set_permissions(stub, std::fs::Permissions::from_mode(0o700)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(fixture.path().to_owned())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let daemon_data = fixture.path().join("data");
    let start = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_orquestrator-rust"));
        command
            .args(["--opencode-url", "http://127.0.0.1:1"])
            .env("ORQ_SSH_FIXTURE_MARKER", &marker)
            .env("PATH", &path);
        Daemon::start_command(&daemon_data, command)
    };
    let daemon = start();
    let mut config = json!({
        "name":"Same host name","host":"a.example.test","username":"fixture","port":22,
        "host_key":"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITestFixtureOnly000000000000000000000000"
    });
    let a = daemon.post("/api/servers", config.clone()).await["id"].clone();
    config["host"] = json!("b.example.test");
    let b = daemon.post("/api/servers", config).await["id"].clone();
    for invalid in [
        "relative",
        "/srv/../elsewhere",
        "/srv/.git",
        "/srv/control\n",
        "/",
    ] {
        assert_eq!(
            daemon
                .request(
                    "/api/sessions",
                    json!({"title":"Invalid","server_id":a,"directory":invalid})
                )
                .await
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        daemon
            .request(
                "/api/sessions",
                json!({
                    "title":"Unknown","server_id":"Same host name","directory":remote
                })
            )
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let one = daemon.post("/api/sessions", json!({
        "title":"Same chat title","server_id":a,"directory":format!("{}///", remote.display())
    })).await;
    let two = daemon
        .post(
            "/api/sessions",
            json!({
                "title":"Same chat title","server_id":b,"directory":remote
            }),
        )
        .await;
    assert_eq!(one["directory"], two["directory"]);
    assert_eq!(one["directory"], json!(remote));
    assert!(!marker.exists());
    drop(daemon);

    let daemon = start();
    let listed: Vec<Value> = daemon.get("/api/sessions").await.json().await.unwrap();
    for (chat, server) in [(&one, &a), (&two, &b)] {
        let entry = listed
            .iter()
            .find(|entry| entry["id"] == chat["id"])
            .unwrap();
        assert_eq!(entry["server_id"], *server);
        assert_eq!(entry["directory"], json!(remote));
    }
    let session = one["id"].as_str().unwrap();
    let chat = format!("/api/sessions/{session}");
    let target: Value = daemon
        .get(&format!("{chat}/server"))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(target["server_id"], a);
    let editor = format!("{chat}/workspace");
    let mut request = json!({
        "revision":target["revision"],"directory":"/other","path":"","operation":{"kind":"list"}
    });
    assert_eq!(
        daemon.request(&editor, request.clone()).await.status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        daemon.request("/api/terminals", json!({
            "target":{"kind":"ssh","session":session,"server_id":a,"revision":target["revision"]},
            "size":{"rows":24,"cols":90}
        })).await.status(),
        StatusCode::BAD_REQUEST
    );
    assert!(!marker.exists());
    request["directory"] = json!(remote);
    let entries = daemon.post(&editor, request.clone()).await;
    assert_eq!(entries["entries"][0]["name"], "from-editor.txt");
    assert!(marker.exists());
    std::fs::remove_file(&marker).unwrap();
    std::fs::remove_dir_all(&remote).unwrap();
    let result = daemon.request(&editor, request.clone()).await;
    assert_eq!(result.status(), StatusCode::BAD_REQUEST);
    assert!(
        result
            .text()
            .await
            .unwrap()
            .contains("No se encontró la carpeta")
    );
    std::fs::remove_file(&marker).unwrap();
    let response = daemon
        .client
        .delete(format!(
            "{}/api/servers/{}",
            daemon.base,
            a.as_str().unwrap()
        ))
        .bearer_auth(&daemon.token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        daemon.request(&editor, request).await.status(),
        StatusCode::CONFLICT
    );
    assert!(!marker.exists());
    let listed: Vec<Value> = daemon.get("/api/sessions").await.json().await.unwrap();
    let removed = listed
        .iter()
        .find(|entry| entry["id"] == one["id"])
        .unwrap();
    assert_eq!(removed["server_id"], a);
    assert_eq!(removed["directory"], json!(remote));
}

#[cfg(unix)]
#[tokio::test]
async fn ssh_status_tracks_confirmed_terminals_by_exact_server_id() {
    use std::os::unix::fs::PermissionsExt;

    const STATUS: &str = "/api/terminals/ssh-status";
    let directory = tempfile::tempdir().unwrap();
    let executable = directory.path().join("ssh");
    // Stay pending until prompted to run the real command-line readiness hook.
    std::fs::write(
        &executable,
        r#"#!/bin/sh
grep -q '^  StrictHostKeyChecking yes$' ssh_config || exit 1
for arg; do
  case "$arg" in LocalCommand=*) hook=${arg#LocalCommand=};; esac
done
test -n "$hook" || exit 1
while IFS= read -r event; do
  case "$event" in
    connect) /bin/sh -c "$hook" || exit 1;;
    disconnect) exit 0;;
    reject) exit 255;;
  esac
done
"#,
    )
    .unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    let old_path = std::env::var_os("PATH").unwrap();
    let path = std::env::join_paths(
        std::iter::once(directory.path().to_owned()).chain(std::env::split_paths(&old_path)),
    )
    .unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_orquestrator-rust"));
    command
        .args(["--opencode-url", "http://127.0.0.1:1"])
        .env("PATH", path);
    let daemon = Daemon::start_command(&directory.path().join("daemon"), command);
    assert_eq!(
        daemon
            .client
            .get(format!("{}{STATUS}", daemon.base))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let config = json!({
        "name":"Identical server","host":"unused.example.test","username":"fixture","port":22,
        "host_key":"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITestFixtureOnly000000000000000000000000"
    });
    let server_a = daemon.post("/api/servers", config.clone()).await;
    let server_b = daemon.post("/api/servers", config).await;
    let a = server_a["id"].as_str().unwrap();
    let b = server_b["id"].as_str().unwrap();
    let session = daemon
        .post("/api/sessions", json!({"title":"Terminal","server_id":a}))
        .await;
    let session = session["id"].as_str().unwrap();
    let reviewed: Value = daemon
        .get(&format!("/api/sessions/{session}/server"))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(reviewed["server_id"], a);
    let terminal_target = |id| {
        json!({
            "target":{"kind":"ssh","session":session,"server_id":id,"revision":reviewed["revision"]},
            "size":{"rows":24,"cols":90}
        })
    };
    assert_eq!(
        daemon
            .request("/api/terminals", terminal_target(b))
            .await
            .status(),
        StatusCode::CONFLICT
    );

    async fn expect_status(daemon: &Daemon, expected: Value) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            let status: Value = daemon.get(STATUS).await.json().await.unwrap();
            if status == expected {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "{status} != {expected}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    let start = || daemon.post("/api/terminals", terminal_target(a));
    let input = |id: String, text: &str| {
        let path = format!("/api/terminals/{id}/input");
        let body = json!({"data":text});
        let daemon = &daemon;
        async move { daemon.post(&path, body).await }
    };
    expect_status(&daemon, json!({})).await;
    let rejected = start().await;
    expect_status(&daemon, json!({(a):"pending"})).await;
    input(rejected["id"].as_str().unwrap().to_owned(), "reject\n").await;
    expect_status(&daemon, json!({})).await;
    let first = start().await;
    expect_status(&daemon, json!({(a):"pending"})).await;
    let first = first["id"].as_str().unwrap();
    input(first.to_owned(), "connect\n").await;
    expect_status(&daemon, json!({(a):"active"})).await;
    let second = start().await;
    let second = second["id"].as_str().unwrap();
    expect_status(&daemon, json!({(a):"active"})).await;
    input(first.to_owned(), "disconnect\n").await;
    expect_status(&daemon, json!({(a):"pending"})).await;
    input(second.to_owned(), "connect\n").await;
    expect_status(&daemon, json!({(a):"active"})).await;
    daemon
        .client
        .delete(format!("{}/api/terminals/{second}", daemon.base))
        .bearer_auth(&daemon.token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    expect_status(&daemon, json!({})).await;
}

#[tokio::test]
async fn human_terminal_and_local_git_use_the_selected_directory() {
    exercise_local_terminal(false).await;
}

#[tokio::test]
async fn chat_folders_use_the_bound_local_editor_and_terminal() {
    exercise_local_terminal(true).await;
}

async fn exercise_local_terminal(bound: bool) {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let directory = tempfile::tempdir().unwrap();
    let repo = directory.path().join("project with spaces & symbols");
    std::fs::create_dir(&repo).unwrap();
    let repo = repo.canonicalize().unwrap();
    assert!(
        Command::new("git")
            .args(["init", "--quiet"])
            .arg(&repo)
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(repo.join("workbench.txt"), "fixture\n").unwrap();
    let daemon = Daemon::start_mode(&directory.path().join("daemon"), None, false);
    let mut git = json!({"directory":repo,"view":"status"});
    let mut target = json!({"kind":"local","directory":repo});
    if bound {
        for invalid in [
            json!("relative"),
            json!(repo.join("workbench.txt")),
            json!(repo.join(".git")),
            json!(repo.join("missing")),
            json!(format!("{}\n", repo.display())),
        ] {
            assert_eq!(
                daemon
                    .request(
                        "/api/sessions",
                        json!({"title":"Invalid","directory":invalid})
                    )
                    .await
                    .status(),
                StatusCode::BAD_REQUEST,
            );
        }
        let chat = daemon
            .post(
                "/api/sessions",
                json!({"title":"Bound tools","directory":repo}),
            )
            .await;
        let id = &chat["id"];
        target = json!({"kind":"chat_local","session":id});
        git["session"] = id.clone();
        let listing = daemon
            .post(
                "/api/workbench/files",
                json!({"session":id,"directory":repo,"path":""}),
            )
            .await;
        assert_eq!(listing["entries"][0]["name"], "workbench.txt");
        let opened = daemon
            .post(
                "/api/workbench/file",
                json!({"session":id,"directory":repo,"path":"workbench.txt"}),
            )
            .await;
        assert_eq!(opened["text"], "fixture\n");
        let saved = daemon
            .client
            .put(format!("{}/api/workbench/file", daemon.base))
            .bearer_auth(&daemon.token)
            .json(&json!({
                "session":id,"directory":repo,"path":"workbench.txt",
                "revision":opened["revision"],"text":"saved\n"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(saved.status(), StatusCode::OK);
        assert_eq!(
            std::fs::read_to_string(repo.join("workbench.txt")).unwrap(),
            "saved\n"
        );
        assert_eq!(
            daemon
                .request(
                    "/api/workbench/files",
                    json!({
                        "session":id,"directory":directory.path(),"path":""
                    })
                )
                .await
                .status(),
            StatusCode::CONFLICT
        );
    }
    let find = daemon.post("/api/workbench/git", git).await;
    assert!(find["text"].as_str().unwrap().contains("?? workbench.txt"));
    let start = daemon
        .post(
            "/api/terminals",
            json!({
                "target":target, "size":{"rows":24,"cols":90}
            }),
        )
        .await;
    let path = format!("/api/terminals/{}", start["id"].as_str().unwrap());
    if bound {
        let list: Value = daemon.get("/api/terminals").await.json().await.unwrap();
        assert_eq!(list[0]["session"], target["session"]);
    }
    assert_eq!(
        daemon
            .client
            .get(format!("{}{path}", daemon.base))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let mut after = 0;
    let mut output = Vec::new();
    let timeout_client = Client::builder()
        .timeout(Duration::from_secs(18))
        .no_proxy()
        .build()
        .unwrap();
    async fn read_until(
        client: &Client,
        daemon: &Daemon,
        path: &str,
        after: &mut u64,
        output: &mut Vec<u8>,
        expected: &[u8],
    ) {
        let result = tokio::time::timeout(Duration::from_secs(36), async {
            loop {
                let snapshot: Value = client
                    .get(format!("{}{path}?after={after}", daemon.base))
                    .bearer_auth(&daemon.token)
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                *after = snapshot["cursor"].as_u64().unwrap();
                let previous = output.len();
                output.extend(STANDARD.decode(snapshot["data"].as_str().unwrap()).unwrap());
                // ConPTY queries the terminal cursor before it renders PowerShell.
                // xterm.js answers in the app; the API-only test supplies its reply here.
                let query = b"\x1b[6n";
                let replies = output[previous.saturating_sub(query.len() - 1)..]
                    .windows(query.len())
                    .filter(|part| *part == query)
                    .count();
                if replies > 0 {
                    daemon
                        .post(
                            &format!("{path}/input"),
                            json!({"data":"\x1b[1;1R".repeat(replies)}),
                        )
                        .await;
                }
                if output.windows(expected.len()).any(|part| part == expected) {
                    break true;
                }
                if snapshot["closed"] == true {
                    break false;
                }
            }
        })
        .await;
        let captured = String::from_utf8_lossy(output);
        assert!(
            matches!(result, Ok(true)),
            "No se recibió {:?} en la terminal. Salida: {:?}",
            String::from_utf8_lossy(expected),
            captured.chars().take(1600).collect::<String>()
        );
    }
    if cfg!(windows) {
        // Wait for Windows PowerShell and its line editor to finish starting before sending input.
        read_until(
            &timeout_client,
            &daemon,
            &path,
            &mut after,
            &mut output,
            b"PS ",
        )
        .await;
    }
    daemon
        .post(&format!("{path}/resize"), json!({"rows":29,"cols":93}))
        .await;
    let command = if cfg!(windows) {
        "if (Test-Path ./workbench.txt) { Write-Output ('ORQ_' + 'PTY_OK') } else { Get-Location }\r"
    } else {
        "test -f ./workbench.txt && printf 'ORQ_%s\\n' PTY_OK\r"
    };
    daemon
        .post(&format!("{path}/input"), json!({"data":command}))
        .await;
    read_until(
        &timeout_client,
        &daemon,
        &path,
        &mut after,
        &mut output,
        b"ORQ_PTY_OK",
    )
    .await;
    let replay: Value = daemon.get(&path).await.json().await.unwrap();
    assert!(
        STANDARD
            .decode(replay["data"].as_str().unwrap())
            .unwrap()
            .windows(b"ORQ_PTY_OK".len())
            .any(|part| part == b"ORQ_PTY_OK")
    );
    let closed = daemon
        .client
        .delete(format!("{}{path}", daemon.base))
        .bearer_auth(&daemon.token)
        .send()
        .await
        .unwrap();
    assert_eq!(closed.status(), StatusCode::OK);
    let gone = daemon
        .client
        .get(format!("{}{path}", daemon.base))
        .bearer_auth(&daemon.token)
        .send()
        .await
        .unwrap();
    assert_eq!(gone.status(), StatusCode::NOT_FOUND);
    if bound {
        std::fs::remove_dir_all(&repo).unwrap();
        let requests = [
            (
                "/api/terminals",
                json!({"target":target,"size":{"rows":24,"cols":90}}),
            ),
            (
                "/api/workbench/files",
                json!({"session":target["session"],"directory":repo,"path":""}),
            ),
        ];
        for (endpoint, body) in &requests {
            assert_eq!(
                daemon.request(endpoint, body.clone()).await.status(),
                StatusCode::CONFLICT
            );
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(directory.path().join("daemon"), &repo).unwrap();
            for (endpoint, body) in requests {
                assert_eq!(
                    daemon.request(endpoint, body).await.status(),
                    StatusCode::CONFLICT
                );
            }
        }
    }
}

#[tokio::test]
async fn project_editor_saves_utf8_shows_a_literal_file_diff_and_rejects_stale_edits() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("repo con espacios");
    std::fs::create_dir(&root).unwrap();
    let path = "texto [1].txt";
    let file = root.join(path);
    let original = b"\xef\xbb\xbfinicial\r\nsegunda\r\n";
    std::fs::write(&file, original).unwrap();
    std::fs::write(root.join("otro.txt"), "dejar intacto").unwrap();
    std::fs::write(root.join("binario"), b"\x00\xff").unwrap();
    assert!(
        Command::new("git")
            .args(["init", "--quiet"])
            .arg(&root)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["--literal-pathspecs", "add", "--", path])
            .status()
            .unwrap()
            .success()
    );
    let daemon = Daemon::start_mode(&temp.path().join("daemon"), None, false);
    let location = json!({"directory":root,"path":path});
    let list = daemon
        .post("/api/workbench/files", json!({"directory":root,"path":""}))
        .await;
    assert!(
        list["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["name"] == path)
    );
    assert!(
        !list["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["name"] == ".git")
    );
    for forbidden in [
        "../some.txt",
        ".git/config",
        "dir\\file",
        "texto [1].txt:alternate",
        "binario",
    ] {
        let response = daemon
            .request(
                "/api/workbench/file",
                json!({"directory":root,"path":forbidden}),
            )
            .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
    let open = daemon.post("/api/workbench/file", location).await;
    assert_eq!(open["newline"], "CRLF");
    assert_eq!(open["text"], "inicial\nsegunda\n");
    let payload = json!({"directory":root,"path":path,"revision":open["revision"],"text":"editado\nsegunda\n"});
    let persist = |value: Value| {
        daemon
            .client
            .put(format!("{}/api/workbench/file", daemon.base))
            .bearer_auth(&daemon.token)
            .json(&value)
            .send()
    };
    let saved: Value = persist(payload.clone())
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(&file).unwrap(),
        b"\xef\xbb\xbfeditado\r\nsegunda\r\n"
    );
    assert_ne!(saved["revision"], open["revision"]);
    let diff = daemon
        .post(
            "/api/workbench/git",
            json!({"directory":root,"file":path,"view":"diff"}),
        )
        .await;
    assert!(diff["text"].as_str().unwrap().contains("+\u{feff}editado"));
    assert!(!diff["text"].as_str().unwrap().contains("otro.txt"));
    std::fs::write(&file, "modificado externamente").unwrap();
    let conflict = persist(
        json!({"directory":root,"path":path,"revision":saved["revision"],"text":"mi borrador"}),
    )
    .await
    .unwrap();
    assert_eq!(conflict.status(), StatusCode::CONFLICT);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "modificado externamente"
    );
    #[cfg(unix)]
    {
        let outside = temp.path().join("fuera.txt");
        std::fs::write(&outside, "fuera").unwrap();
        std::os::unix::fs::symlink(outside, root.join("enlace")).unwrap();
        assert_eq!(
            daemon
                .request(
                    "/api/workbench/file",
                    json!({"directory":root,"path":"enlace"})
                )
                .await
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
}

#[tokio::test]
async fn git_commit_only_includes_reviewed_index_and_requires_fresh_review() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("repo");
    std::fs::create_dir(&root).unwrap();
    let git = |arguments: &[&str]| {
        let output = Command::new("git").arg("-C").arg(&root).args(arguments).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    };
    git(&["init", "--quiet"]);
    git(&["config", "user.name", "Orquestrator Test"]);
    git(&["config", "user.email", "test@example.invalid"]);
    git(&["config", "commit.gpgsign", "false"]);
    std::fs::write(root.join("a [1].txt"), "revisado\n").unwrap();
    std::fs::write(root.join("b.txt"), "aparte\n").unwrap();
    let daemon = Daemon::start_mode(&temp.path().join("daemon"), None, false);
    let directory = json!({ "directory": root });
    let files = daemon.post("/api/workbench/git/changes", directory.clone()).await;
    assert_eq!(files.as_array().unwrap().len(), 2);
    daemon.post("/api/workbench/git/index", json!({
        "directory": root, "path": "a [1].txt", "action": "stage"
    })).await;
    let initial = daemon.post("/api/workbench/git/review", directory.clone()).await;
    assert!(initial["diff"].as_str().unwrap().contains("+revisado"));
    daemon.post("/api/workbench/git/index", json!({
        "directory": root, "path": "b.txt", "action": "stage"
    })).await;
    let stale = daemon.request("/api/workbench/git/commit", json!({
        "directory": root, "revision": initial["revision"], "message": "Guardar primer archivo"
    })).await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    daemon.post("/api/workbench/git/index", json!({
        "directory": root, "path": "b.txt", "action": "unstage"
    })).await;
    let review = daemon.post("/api/workbench/git/review", directory).await;
    daemon.post("/api/workbench/git/commit", json!({
        "directory": root, "revision": review["revision"], "message": "Guardar primer archivo"
    })).await;
    assert_eq!(git(&["ls-tree", "--name-only", "HEAD"]).trim(), "a [1].txt");
    assert_eq!(std::fs::read_to_string(root.join("b.txt")).unwrap(), "aparte\n");
}

#[tokio::test]
async fn improvement_task_runs_cargo_in_its_copy_and_keeps_results_on_restart() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("repo de mejoras");
    let manifest = repo.join("rust-mvp");
    std::fs::create_dir_all(manifest.join("src")).unwrap();
    std::fs::write(
        manifest.join("Cargo.toml"),
        "[package]\nname = \"orq-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    ).unwrap();
    std::fs::write(
        manifest.join("Cargo.lock"),
        "version = 3\n\n[[package]]\nname = \"orq-fixture\"\nversion = \"0.1.0\"\n",
    ).unwrap();
    let original = "#[test]\nfn check_answer() { assert_eq!(2 + 2, 4); }\n";
    let source = manifest.join("src/lib.rs");
    std::fs::write(&source, original).unwrap();
    let git = |args: &[&str]| {
        let output = Command::new("git").arg("-C").arg(&repo).args(args).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Orquestrator Test"]);
    git(&["config", "user.email", "test@example.invalid"]);
    git(&["config", "core.autocrlf", "false"]);
    git(&["add", "--", "rust-mvp"]);
    git(&["-c", "commit.gpgsign=false", "commit", "-qm", "Base"]);
    std::fs::write(&source, "borrador en la carpeta original").unwrap();

    let data = temp.path().join("daemon");
    let daemon = Daemon::start_mode(&data, None, false);
    let task = daemon.post("/api/workbench/improvements", json!({
        "repository":repo, "objective":"Verificar la suma", "acceptance":"Cargo test pasa"
    })).await;
    assert_eq!(task["base_commit"], git(&["rev-parse", "HEAD"]).trim());
    let copy = std::path::PathBuf::from(task["directory"].as_str().unwrap());
    let copy_source = copy.join("rust-mvp/src/lib.rs");
    assert_eq!(std::fs::read_to_string(&copy_source).unwrap(), original);
    let route = format!("/api/workbench/improvements/{}", task["id"].as_str().unwrap());
    daemon.post(&format!("{route}/test"), json!({})).await;
    let wait = |state, log: &'static str| {
        let daemon = &daemon;
        let route = &route;
        async move {
            tokio::time::timeout(Duration::from_secs(25), async {
                loop {
                    let current: Value = daemon.get(route).await.json().await.unwrap();
                    if current["check"]["state"] == state
                        && current["check"]["output"].as_str().is_some_and(|s| s.contains(log))
                    {
                        return current;
                    }
                    if current["check"]["state"] == "failed" {
                        panic!("Cargo rechazó la prueba: {}", current["check"]["output"]);
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }).await.expect("La prueba de Cargo no alcanzó el estado esperado")
        }
    };
    wait("passed", "check_answer").await;
    std::fs::write(&copy_source, "#[test]\nfn wait_to_cancel() { std::thread::sleep(std::time::Duration::from_secs(90)); }\n").unwrap();
    daemon.post(&format!("{route}/test"), json!({})).await;
    let running = wait("running", "running 1 test").await;
    assert_eq!(
        daemon.request(&format!("{route}/cancel-test"), json!({"check":"old"})).await.status(),
        StatusCode::CONFLICT
    );
    daemon.post(&format!("{route}/cancel-test"), json!({"check":running["check"]["id"]})).await;
    let cancelled = wait("cancelled", "running 1 test").await;
    assert_eq!(std::fs::read_to_string(source).unwrap(), "borrador en la carpeta original");
    drop(daemon);

    let restarted = Daemon::start_mode(&data, None, false);
    let saved: Value = restarted.get(&route).await.json().await.unwrap();
    assert_eq!(saved["task"]["acceptance"], "Cargo test pasa");
    assert_eq!(saved["check"], cancelled["check"]);
}
