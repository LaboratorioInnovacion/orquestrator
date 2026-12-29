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
        Self::start_with_profile(data, None)
    }

    fn start_with_profile(data: &Path, profile: Option<&Path>) -> Self {
        Self::start_mode(data, profile, true)
    }

    fn start_mode(data: &Path, profile: Option<&Path>, demo: bool) -> Self {
        Self::start_options(data, profile, demo, false)
    }

    fn start_options(data: &Path, profile: Option<&Path>, demo: bool, web_setup: bool) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_orquestrator-rust"));
        if demo {
            command.arg("--demo");
        } else {
            command.args(["--opencode-url", "http://127.0.0.1:1"]);
        }
        if let Some(profile) = profile {
            command.arg("--profile").arg(profile);
        }
        if web_setup {
            command.arg("--web-setup");
        }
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

#[tokio::test]
async fn human_terminal_and_local_git_use_the_selected_directory() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let directory = tempfile::tempdir().unwrap();
    let repo = directory.path().join("project with spaces");
    std::fs::create_dir(&repo).unwrap();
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
    let find = daemon
        .post(
            "/api/workbench/git",
            json!({"directory":repo,"view":"status"}),
        )
        .await;
    assert!(find["text"].as_str().unwrap().contains("?? workbench.txt"));
    let start = daemon
        .post(
            "/api/terminals",
            json!({
                "target":{"kind":"local","directory":repo}, "size":{"rows":24,"cols":90}
            }),
        )
        .await;
    let path = format!("/api/terminals/{}", start["id"].as_str().unwrap());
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
