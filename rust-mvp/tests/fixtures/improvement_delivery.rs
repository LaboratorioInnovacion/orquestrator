use super::{Daemon, StatusCode, Value, json};
use sha2::{Digest, Sha256};
use std::{fs, path::Path, process::Command, time::Duration};

const ORIGINAL: &str = "before\n";
const UPDATED: &str = "approved\n";

fn git(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

async fn state(daemon: &Daemon, route: &str) -> Value {
    daemon.get(route).await.json().await.unwrap()
}

async fn reject(daemon: &Daemon, delivery: &str, proposal: &str) {
    let response = daemon.request(delivery, json!({"proposal":proposal})).await;
    assert_eq!(
        response.status(),
        StatusCode::CONFLICT,
        "{}",
        response.text().await.unwrap()
    );
}

async fn wait_for_check(daemon: &Daemon, route: &str, check: &Value, expected: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let current = state(daemon, route).await["check"].clone();
            if current["id"] == *check && current["state"] != "running" {
                assert_eq!(current["state"], expected, "{current}");
                return current;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("Python fixture did not finish")
}

#[tokio::test]
async fn local_delivery_preserves_source_and_persists_exact_commit_and_real_preview_evidence() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("source");
    let remote = temp.path().join("not-published");
    fs::create_dir(&repo).unwrap();
    fs::create_dir(&remote).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&remote, &["init", "-q", "--bare"]);
    git(
        &repo,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git(&repo, &["config", "user.name", "Delivery Fixture"]);
    git(&repo, &["config", "user.email", "delivery@example.invalid"]);
    git(&repo, &["config", "core.autocrlf", "false"]);
    fs::write(repo.join("answer.txt"), ORIGINAL).unwrap();
    fs::write(
        repo.join("test_delivery.py"),
        "from pathlib import Path\nimport unittest\n\nclass DeliveryTest(unittest.TestCase):\n    def test_approved_delivery_content(self):\n        self.assertEqual(Path('answer.txt').read_text(), 'approved\\n')\n        self.assertEqual(Path('new file.txt').read_text(), 'new\\n')\n",
    )
    .unwrap();
    git(&repo, &["add", "answer.txt", "test_delivery.py"]);
    git(
        &repo,
        &["-c", "commit.gpgsign=false", "commit", "-qm", "base"],
    );
    let base = git(&repo, &["rev-parse", "HEAD"]).trim().to_owned();
    fs::write(repo.join("answer.txt"), "source draft\n").unwrap();
    git(&repo, &["add", "answer.txt"]);
    let source_status = git(&repo, &["status", "--porcelain=v1"]);
    let source_index = git(&repo, &["diff", "--cached"]);

    let data = temp.path().join("daemon");
    let daemon = Daemon::start_mode(&data, None, false);
    let entry = json!({
        "repository":repo, "objective":"Deliver an approved change",
        "acceptance":"The fixture reads both approved files", "test_profile":"unittest",
    });
    let task = daemon
        .post("/api/workbench/improvements", entry.clone())
        .await;
    let other = daemon.post("/api/workbench/improvements", entry).await;
    let id = task["id"].as_str().unwrap();
    let route = format!("/api/workbench/improvements/{id}");
    let delivery = format!("{route}/delivery");
    let other_id = other["id"].as_str().unwrap();
    let other_route = format!("/api/workbench/improvements/{other_id}");
    let copy = Path::new(task["directory"].as_str().unwrap());
    let task_ref = format!("refs/heads/{}", task["branch"].as_str().unwrap());
    let proposal = "b0f2eadb-dcab-43b4-a352-87575caa8870";
    let reference = "refs/heads/orq/entrega-b0f2eadbdcab43b4a35287575caa8870";
    let sqlite = rusqlite::Connection::open(data.join("chat.sqlite")).unwrap();
    let revision: String = Sha256::digest(ORIGINAL)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let changes = json!([
        {"path":"answer.txt","revision":revision,
         "replacement":UPDATED,"diff":"--- \"a/answer.txt\"\n+++ \"b/answer.txt\"\n@@ -1,1 +1,1 @@\n-before\n+approved\n"},
        {"path":"new file.txt","revision":null,"replacement":"new\n",
         "diff":"diff --git \"a/new file.txt\" \"b/new file.txt\"\nnew file mode 100644\n--- /dev/null\n+++ \"b/new file.txt\"\n@@ -0,0 +1,1 @@\n+new\n"},
    ]);
    // Only generation is stubbed. Preview, approval, application, delivery and replay use the daemon.
    sqlite.execute(
        "INSERT INTO improvement_proposals(id,task,state,summary,changes) VALUES(?1,?2,'pending','Fixture',?3)",
        rusqlite::params![proposal, id, changes.to_string()],
    ).unwrap();
    let before = git(&repo, &["show-ref"]);
    reject(&daemon, &delivery, proposal).await;
    reject(&daemon, &format!("{other_route}/delivery"), proposal).await;
    assert_eq!(git(&repo, &["show-ref"]), before);
    let preview = daemon
        .post(
            &format!("{route}/preview-test"),
            json!({"proposal":proposal}),
        )
        .await;
    let evidence = wait_for_check(&daemon, &route, &preview["id"], "passed").await;
    assert_eq!(evidence["base_commit"], base);
    assert_eq!(evidence["proposal"], proposal);
    assert!(
        evidence["output"]
            .as_str()
            .unwrap()
            .contains("test_approved_delivery_content")
    );
    // A newer, unrelated run must not be attributed to this proposal or hide the exact preview.
    let generic = daemon.post(&format!("{route}/test"), json!({})).await;
    wait_for_check(&daemon, &route, &generic["id"], "failed").await;
    let cache = copy.join("__pycache__");
    if cache.exists() {
        fs::remove_dir_all(cache).unwrap();
    }
    assert_eq!(
        daemon
            .post(
                &format!("{route}/review"),
                json!({"proposal":proposal,"approve":true})
            )
            .await["state"],
        "applied"
    );
    assert_eq!(state(&daemon, &route).await["delivery"]["ready"], true);
    reject(&daemon, &delivery, "stale-proposal").await;
    reject(&daemon, &format!("{other_route}/delivery"), proposal).await;
    let untested = "68353634-c4cd-46ef-82a7-ecf6376437c5";
    sqlite.execute(
        "INSERT INTO improvement_proposals(id,task,state,summary,changes) VALUES(?1,?2,'pending','Fixture',?3)",
        rusqlite::params![untested, other_id, changes.to_string()],
    ).unwrap();
    daemon
        .post(
            &format!("{other_route}/review"),
            json!({"proposal":untested,"approve":true}),
        )
        .await;
    let generic_pass = daemon.post(&format!("{other_route}/test"), json!({})).await;
    wait_for_check(&daemon, &other_route, &generic_pass["id"], "passed").await;
    assert_eq!(
        state(&daemon, &other_route).await["delivery"]["ready"],
        false
    );
    reject(&daemon, &format!("{other_route}/delivery"), untested).await;
    fs::write(copy.join("unrelated.txt"), "must not commit\n").unwrap();
    reject(&daemon, &delivery, proposal).await;
    fs::remove_file(copy.join("unrelated.txt")).unwrap();
    git(copy, &["add", "--", "answer.txt"]);
    reject(&daemon, &delivery, proposal).await;
    git(copy, &["reset", "-q", "HEAD", "--", "answer.txt"]);
    fs::write(copy.join("answer.txt"), "not what was approved\n").unwrap();
    reject(&daemon, &delivery, proposal).await;
    fs::write(copy.join("answer.txt"), UPDATED).unwrap();
    let other_copy = Path::new(other["directory"].as_str().unwrap());
    let held_copy = copy.with_extension("held");
    fs::rename(copy, &held_copy).unwrap();
    fs::rename(other_copy, copy).unwrap();
    reject(&daemon, &delivery, proposal).await;
    fs::rename(copy, other_copy).unwrap();
    fs::rename(held_copy, copy).unwrap();
    let changed_base = git(
        copy,
        &["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "advanced"],
    );
    git(copy, &["update-ref", &task_ref, changed_base.trim(), &base]);
    reject(&daemon, &delivery, proposal).await;
    git(copy, &["update-ref", &task_ref, &base, changed_base.trim()]);
    assert_eq!(git(&repo, &["show-ref"]), before);

    // An existing ref is never taken over, even if it currently points to the original base.
    git(&repo, &["update-ref", reference, &base]);
    reject(&daemon, &delivery, proposal).await;
    assert_eq!(git(&repo, &["rev-parse", reference]).trim(), base);
    git(&repo, &["update-ref", "-d", reference, &base]);

    // Force Git's atomic ref update to fail after the intent is persisted; then retry after restart.
    let lock = repo.join(".git").join(format!("{reference}.lock"));
    fs::create_dir_all(lock.parent().unwrap()).unwrap();
    fs::write(&lock, "").unwrap();
    reject(&daemon, &delivery, proposal).await;
    assert_eq!(git(&repo, &["show-ref"]), before);
    let planned: (String, bool) = sqlite
        .query_row(
            "SELECT commit_id,prepared FROM improvement_deliveries WHERE proposal=?1",
            [proposal],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert!(!planned.1);
    fs::remove_file(&lock).unwrap();
    drop(daemon);
    let daemon = Daemon::start_mode(&data, None, false);

    // Git reference hooks are not part of the approved local delivery.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let hook = repo.join(".git/hooks/reference-transaction");
        fs::write(&hook, "#!/bin/sh\nexit 42\n").unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o700)).unwrap();
        git(
            &repo,
            &[
                "config",
                "core.hooksPath",
                hook.parent().unwrap().to_str().unwrap(),
            ],
        );
    }
    let receipt = daemon.post(&delivery, json!({"proposal":proposal})).await;
    assert_eq!(receipt["receipt"]["prepared"], true);
    assert_eq!(receipt["receipt"]["commit"], planned.0);
    assert_eq!(receipt["check"], evidence);
    assert_eq!(
        git(&repo, &["rev-list", "--parents", "-n1", reference]).trim(),
        format!("{} {base}", planned.0)
    );
    assert_eq!(
        git(&repo, &["diff", "--name-only", &base, reference]),
        "answer.txt\nnew file.txt\n"
    );
    assert_eq!(
        git(&repo, &["show", &format!("{reference}:answer.txt")]),
        UPDATED
    );
    assert_eq!(
        git(&repo, &["show", &format!("{reference}:new file.txt")]),
        "new\n"
    );
    assert_eq!(
        git(&repo, &["symbolic-ref", "HEAD"]).trim(),
        "refs/heads/main"
    );
    assert_eq!(git(&repo, &["rev-parse", "main"]).trim(), base);
    assert_eq!(git(copy, &["symbolic-ref", "HEAD"]).trim(), task_ref);
    assert_eq!(git(copy, &["rev-parse", "HEAD"]).trim(), base);
    assert!(git(copy, &["diff", "--cached"]).is_empty());
    assert_eq!(
        git(copy, &["status", "--porcelain=v1"]),
        " M answer.txt\n?? \"new file.txt\"\n"
    );
    assert_eq!(git(&repo, &["status", "--porcelain=v1"]), source_status);
    assert_eq!(git(&repo, &["diff", "--cached"]), source_index);
    assert_eq!(
        fs::read_to_string(repo.join("answer.txt")).unwrap(),
        "source draft\n"
    );
    assert!(git(&remote, &["for-each-ref"]).is_empty());
    let refs = git(&repo, &["show-ref"]);
    assert_eq!(
        refs.lines()
            .filter(|line| !before.lines().any(|old| old == *line))
            .count(),
        1
    );
    assert_eq!(
        daemon.post(&delivery, json!({"proposal":proposal})).await,
        receipt
    );
    assert_eq!(git(&repo, &["show-ref"]), refs);
    // Simulate interruption after the ref transaction, before the receipt was finalized.
    sqlite
        .execute(
            "UPDATE improvement_deliveries SET prepared=0 WHERE proposal=?1",
            [proposal],
        )
        .unwrap();
    assert_eq!(
        daemon.post(&delivery, json!({"proposal":proposal})).await,
        receipt
    );
    assert_eq!(git(&repo, &["show-ref"]), refs);
    drop(daemon);
    let daemon = Daemon::start_mode(&data, None, false);
    assert_eq!(state(&daemon, &route).await["delivery"], receipt);
    let newer = "0bf2eadb-dcab-43b4-a352-87575caa8870";
    sqlite
        .execute(
            "INSERT INTO improvement_proposals(id,task,state) VALUES(?1,?2,'discarded')",
            [newer, id],
        )
        .unwrap();
    reject(&daemon, &delivery, proposal).await;
    assert_eq!(git(&repo, &["show-ref"]), refs);
}
