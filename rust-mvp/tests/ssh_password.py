"""Exercise the actual system OpenSSH client with a throwaway loopback server."""
import argparse
import base64
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
import secrets
import shutil
import socketserver
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from urllib.error import HTTPError
from pathlib import Path

import paramiko


class PasswordServer(paramiko.ServerInterface):
    def __init__(self, server):
        self.server = server
        self.executed = threading.Event()
        self.command = None

    def get_allowed_auths(self, username):
        return "password"

    def check_auth_password(self, username, password):
        self.server.auth_attempts.append((username, password))
        if username == "tester" and password == self.server.password:
            return paramiko.AUTH_SUCCESSFUL
        return paramiko.AUTH_FAILED

    def check_channel_request(self, kind, channel_id):
        if kind == "session":
            return paramiko.OPEN_SUCCEEDED
        return paramiko.OPEN_FAILED_ADMINISTRATIVELY_PROHIBITED

    def check_channel_exec_request(self, channel, command):
        if command in (b"true", b"/usr/bin/python3 -I -"):
            self.command = command
            self.executed.set()
            return True
        return False


class SshHandler(socketserver.BaseRequestHandler):
    def handle(self):
        with paramiko.Transport(self.request) as transport:
            transport.add_server_key(self.server.host_key)
            session = PasswordServer(self.server)
            try:
                transport.start_server(server=session)
                channel = transport.accept(5)
                if channel and session.executed.wait(5):
                    if session.command == b"/usr/bin/python3 -I -":
                        channel.settimeout(5)
                        received = channel.makefile("rb").read(96 * 1024)
                        if received.startswith(b"ORQ_REQUEST = '") and sys.platform == "linux":
                            line = received.split(b"\n", 1)[0]
                            encoded = line.removeprefix(b"ORQ_REQUEST = '").removesuffix(b"'")
                            payload = json.loads(base64.b64decode(encoded, validate=True))
                            if payload["directory"] != str(self.server.project):
                                channel.send_exit_status(1)
                                return
                            helper = Path(__file__).resolve().parents[1] / "src/servers/workspace.py"
                            result = subprocess.run(
                                [sys.executable, "-I", "-"], input=line + b"\n" + helper.read_bytes(),
                                capture_output=True, check=True, timeout=5,
                            )
                            channel.sendall(result.stdout)
                        elif b"import apt_pkg" in received:
                            report = {"ubuntu": "noble", "oldest_index": 1735689600,
                                      "total": 0, "packages": []}
                            channel.sendall(("ORQ_PATCHES_V1 " + json.dumps(report) + "\n").encode())
                        else:
                            channel.send_exit_status(1)
                            return
                    channel.send_exit_status(0)
                    channel.shutdown_write()
                    # Keep the transport alive while OpenSSH processes the exit status
                    # and acknowledges the channel close.
                    channel.close()
                    deadline = time.monotonic() + 2
                    while transport.is_active() and time.monotonic() < deadline:
                        time.sleep(0.02)
            except (EOFError, OSError, paramiko.SSHException):
                # Discovery and a rejected host key close the transport without a session.
                return


class Fixture(socketserver.ThreadingTCPServer):
    daemon_threads = True


class ModelFixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def reply(self, data):
        encoded = json.dumps(data).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(encoded)))
        self.end_headers()
        self.wfile.write(encoded)

    def do_GET(self):
        if self.path == "/provider":
            self.reply({"connected": ["openai"], "all": [{"id": "openai", "models": {"fixture": {
                "id": "fixture", "capabilities": {"input": {"text": True}, "output": {"text": True}},
            }}}]})
        elif self.path == "/provider/auth":
            self.reply({"openai": [{"type": "oauth", "label": "Codex device code"}]})
        else:
            self.send_error(404)

    def do_POST(self):
        length = int(self.headers.get("Content-Length", 0))
        data = json.loads(self.rfile.read(length)) if length else {}
        if self.path == "/provider/openai/oauth/authorize":
            self.reply({"url": "https://auth.openai.com/codex/device", "method": "auto",
                        "instructions": "Enter code: TEST-2468"})
            return
        if self.path == "/provider/openai/oauth/callback":
            self.server.relinks += 1
            self.reply(True)
            return
        if self.path == "/instance/dispose":
            self.reply(True)
            return
        if self.path == "/session":
            self.reply({"id": "fixture", "permission": data["permission"]})
        elif self.path == "/session/fixture/message":
            history = json.loads(data["parts"][0]["text"])
            prompt = json.loads(history[0]["content"])
            self.server.prompts.append(prompt)
            if "protocol" in prompt:
                if prompt["objective"].startswith("Reinicio"):
                    reply = resumed_agent_reply(self.server, history, prompt["objective"])
                elif prompt["objective"].startswith("Perfil "):
                    reply = profile_agent_reply(history, prompt["objective"].split()[1])
                else:
                    reply = agent_reply(history, prompt)
            elif "files" in prompt:
                reply = {"summary": "Mejora y prueba", "changes": [
                    {"path": file["path"], "text": (file["text"] or "").rstrip("\n") + "\npropuesta\n"}
                    for file in prompt["files"]
                ]}
            else:
                reply = {"summary": "Cambiar una línea", "text": "versión aprobada\n"}
            self.reply({"parts": [{"type": "text", "text": json.dumps(reply)}]})
        else:
            self.send_error(404)

    def do_DELETE(self):
        self.reply({"deleted": True})


def check_workspace(call, ssh, provider, target):
    call("/model", {"model": "fixture"})
    chat = call("/sessions", {"title": "Prueba de propuesta", "server_id": target["id"]})
    base = "/sessions/" + chat["id"]
    destination = call(base + "/server")
    file = ssh.project / "prueba.txt"
    file.write_text("versión inicial\n", encoding="utf-8")
    (ssh.project / ".env").write_text("versión secreta", encoding="utf-8")
    common = {"revision": destination["revision"], "password": ssh.password,
              "directory": str(ssh.project)}
    opened = call(base + "/workspace", {**common, "path": file.name, "operation": {"kind": "open"}})
    requirement = {**common, "expected": opened["revision"], "path": file.name,
                   "instruction": "Cambiar la línea", "search": "versión"}
    proposal = call(base + "/workspace/proposals", requirement)
    assert proposal["after"] == "versión aprobada\n"
    assert file.read_text(encoding="utf-8") == "versión inicial\n", "proposal wrote to the VPS before approval"
    context = provider.prompts[-1]
    assert context["original"] == "versión inicial\n"
    assert [hit["path"] for hit in context["search_context"]["matches"]] == [file.name]
    assert ssh.password not in json.dumps(context) and "versión secreta" not in json.dumps(context, ensure_ascii=False)
    competing = call(base + "/workspace/proposals", requirement)
    apply = base + "/workspace/proposals/" + proposal["id"] + "/apply"
    call(apply, {"password": ssh.password})
    assert file.read_text(encoding="utf-8") == "versión aprobada\n"
    stale = base + "/workspace/proposals/" + competing["id"] + "/apply"
    try:
        call(stale, {"password": ssh.password})
    except HTTPError as error:
        assert error.code == 409
    else:
        raise AssertionError("a stale proposal overwrote the approved revision")
    try:
        call(apply, {"password": ssh.password})
    except HTTPError as error:
        assert error.code == 404
    else:
        raise AssertionError("approval was accepted a second time")


def check_local_improvement(call, provider, project):
    def git(*args):
        return subprocess.check_output(["git", "-C", str(project), *args], text=True).strip()

    git("init", "-q")
    git("config", "user.name", "Orquestrator Test")
    git("config", "user.email", "test@example.invalid")
    source = project / "local.txt"
    source.write_text("versión confirmada", encoding="utf-8")
    git("add", "--", source.name)
    git("-c", "commit.gpgsign=false", "commit", "-qm", "Base")
    source.write_text("borrador original", encoding="utf-8")
    call("/model", {"model": "fixture"})
    chat = call("/sessions", {"title": "Conversación antes del cambio"})
    assert call("/codex/device", {})["state"] == "starting"
    for _ in range(80):
        if call("/codex/device")["state"] == "authorized":
            break
        time.sleep(0.05)
    else:
        raise AssertionError("device code authorization did not finish")
    assert provider.relinks == 1
    assert any(item["id"] == chat["id"] for item in call("/sessions"))
    assert call("/settings")["selected"] == "fixture"

    try:
        copy = call("/workbench/git/worktree", {"directory": str(project)})
    except HTTPError as error:
        raise AssertionError(f"Worktree API: {error.read().decode()}") from error
    assert copy["branch"].startswith("orq/mejora-")
    sandbox = Path(copy["directory"]) / source.name
    assert sandbox.read_text(encoding="utf-8") == "versión confirmada"
    location = {"directory": str(sandbox.parent), "path": sandbox.name}
    opened = call("/workbench/file", location)
    proposal = call("/workbench/proposals", {
        **location, "expected": opened["revision"], "instruction": "Actualizar el archivo local",
    })
    assert sandbox.read_text(encoding="utf-8") == "versión confirmada"
    call("/workbench/proposals/" + proposal["id"] + "/apply", {})
    assert sandbox.read_text(encoding="utf-8") == "versión aprobada\n"
    assert source.read_text(encoding="utf-8") == "borrador original"


def check_task_proposal(call, project):
    subprocess.run(["git", "-C", str(project), "config", "core.autocrlf", "false"], check=True)
    first = project / "local.txt"
    second = project / "prueba de edición.txt"
    second.write_bytes("cobertura\r\n".encode())
    (project / ".env").write_text("cobertura edición", encoding="utf-8")
    crate = project / "rust-mvp"
    (crate / "src").mkdir(parents=True)
    (crate / "Cargo.toml").write_text(
        '[package]\nname="orq-preview"\nversion="0.1.0"\nedition="2021"\n', encoding="utf-8",
    )
    (crate / "Cargo.lock").write_text(
        'version=3\n[[package]]\nname="orq-preview"\nversion="0.1.0"\n', encoding="utf-8",
    )
    (crate / "src" / "lib.rs").write_text("#[test] fn preview_fixture() {}\n", encoding="utf-8")
    subprocess.run(["git", "-C", str(project), "add", "--", second.name, ".env", "rust-mvp"], check=True)
    subprocess.run(["git", "-C", str(project), "-c", "commit.gpgsign=false",
                    "commit", "-qm", "Agregar prueba"], check=True)
    task = call("/workbench/improvements", {
        "repository": str(project), "objective": "Revisar cobertura de edición",
        "acceptance": "Conservar la cobertura",
    })
    route = "/workbench/improvements/" + task["id"]
    worktree = Path(task["directory"])
    base = worktree / first.name
    test = worktree / second.name
    new_test = worktree / "otra prueba.txt"

    result = call(route + "/suggestions", {})
    assert [item["path"] for item in result["files"]] == [second.name], result
    assert result["files"][0]["path_terms"] == ["edición"]
    assert result["files"][0]["content_terms"] == ["cobertura"]
    assert call(route)["proposal"] is None
    assert test.read_bytes() == second.read_bytes()

    def propose():
        accepted = call(route + "/proposal", {"files": [first.name, second.name], "new_files": [new_test.name]})
        for _ in range(120):
            result = call(route)["proposal"]
            if result["id"] == accepted["id"] and result["state"] != "generating":
                assert result["state"] == "pending", result["error"]
                return result
            time.sleep(0.05)
        raise AssertionError("task proposal did not finish")

    proposal = propose()
    assert len(proposal["changes"]) == 3
    assert "new file mode 100644" in proposal["changes"][2]["diff"]
    assert "+propuesta" in proposal["changes"][0]["diff"]
    original_base = base.read_bytes()
    assert "propuesta" not in base.read_text(encoding="utf-8")
    assert test.read_bytes() == second.read_bytes()
    preview = call(route + "/preview-test", {"proposal": proposal["id"]})
    for _ in range(200):
        current = call(route)
        check = current["check"]
        if check["id"] == preview["id"] and check["state"] != "running":
            assert check["state"] == "passed", check["output"]
            assert "test preview_fixture ... ok" in check["output"]
            assert check["proposal"] == proposal["id"] and check["base_commit"] == task["base_commit"]
            assert current["proposal"]["state"] == "pending"
            break
        time.sleep(0.15)
    else:
        raise AssertionError("preview tests did not finish")
    assert base.read_bytes() == original_base
    assert not new_test.exists()
    test.write_bytes(b"revision externa\r\n")
    try:
        call(route + "/review", {"proposal": proposal["id"], "approve": True})
    except HTTPError as error:
        assert error.code == 409
    else:
        raise AssertionError("obsolete proposal was applied")
    assert base.read_bytes() == original_base
    assert not new_test.exists()
    assert test.read_bytes() == b"revision externa\r\n"

    collision = propose()
    new_test.write_bytes(b"archivo creado mientras esperaba")
    try:
        call(route + "/review", {"proposal": collision["id"], "approve": True})
    except HTTPError as error:
        assert error.code == 409
    else:
        raise AssertionError("proposal overwrote a newly created file")
    assert base.read_bytes() == original_base
    assert new_test.read_bytes() == b"archivo creado mientras esperaba"
    new_test.unlink()

    fresh = propose()
    assert fresh["id"] != proposal["id"]
    call(route + "/review", {"proposal": fresh["id"], "approve": True})
    assert base.read_text(encoding="utf-8").endswith("propuesta\n")
    assert test.read_bytes() == b"revision externa\r\npropuesta\r\n"
    assert new_test.read_bytes() == b"\npropuesta\n"
    assert call(route)["proposal"]["state"] == "applied"
    assert call(route)["proposal"]["reviewed_at"]
    assert first.read_text(encoding="utf-8") == "borrador original"
    assert second.read_bytes() == "cobertura\r\n".encode()


def agent_reply(history, prompt):
    source = "rust-mvp/src/lib.rs"
    regression = "rust-mvp/tests/addition.rs"
    if "cancelar" in prompt["objective"]:
        time.sleep(1)
        return {"action": "list"}
    actions = [
        {"action": "search", "text": "sum_values"},
        {"action": "read", "path": ".env"},
        {"action": "edit", "path": source, "text": "unexpected"},
        {"action": "read", "path": source},
        {"action": "edit", "path": regression, "text":
         "#[test] fn sum_regression() { assert_eq!(orq_preview::sum_values(5, 3), 8); }\n"},
        {"action": "test"},
        {"action": "edit", "path": source, "text":
         "pub fn sum_values(a: i32, b: i32) -> i32 { a + b }\n"},
        {"action": "finish", "summary": "Intento prematuro"},
        {"action": "test"},
        {"action": "finish", "summary": "Corregida la suma con una prueba de regresión."},
    ]
    step = (len(history) - 1) // 2
    if step:
        result = json.loads(history[-1]["content"])["action_result"]
        if step == 1:
            assert result["matches"][0]["path"] == source, result
        if step in (2, 3, 8):
            assert "error" in result, result
        if step == 4:
            assert "a - b" in result["text"], result
        if step == 6:
            assert result["status"] == "failed" and "sum_regression" in result["output"], result
        if step == 9:
            assert result["status"] == "passed" and "sum_regression" in result["output"], result
    return actions[step]


def check_local_agent(call, project):
    crate = project / "rust-mvp"
    source = crate / "src" / "lib.rs"
    original = "pub fn sum_values(a: i32, b: i32) -> i32 { a - b }\n"
    source.write_text(original, encoding="utf-8")
    (crate / "tests").mkdir()
    (crate / "tests" / "smoke.rs").write_text("#[test] fn smoke() {}\n", encoding="utf-8")
    git = ["git", "-C", str(project)]
    subprocess.run([*git, "add", "rust-mvp"], check=True)
    subprocess.run([*git, "-c", "commit.gpgsign=false", "commit", "-qm", "Fixture de suma"], check=True)

    def new_task(objective):
        task = call("/workbench/improvements", {"repository": str(project), "objective": objective,
                                                "acceptance": "La prueba de suma debe pasar."})
        return task, "/workbench/improvements/" + task["id"]

    def wait(route):
        for _ in range(600):
            detail = call(route)
            if detail["check"]["state"] != "running":
                return detail
            time.sleep(0.1)
        raise AssertionError("local agent did not finish")

    task, route = new_task("Investigar por qué sum_values calcula mal")
    worktree = Path(task["directory"])
    try:
        call(route + "/agent", {"allow_cargo": False})
    except HTTPError as error:
        assert error.code == 400
    else:
        raise AssertionError("agent ran Cargo without permission")
    run = call(route + "/agent", {"allow_cargo": True})
    detail = wait(route)
    proposal, check = detail["proposal"], detail["check"]
    assert proposal["state"] == "pending" and check["state"] == "passed", detail
    assert check["agent"] and check["proposal"] == run["id"] == proposal["id"]
    assert check["base_commit"] == task["base_commit"]
    assert "Resultado de Cargo: failed" in check["output"]
    assert "Resultado de Cargo: passed" in check["output"]
    assert len(proposal["changes"]) == 2
    assert (worktree / "rust-mvp/src/lib.rs").read_text(encoding="utf-8") == original
    assert not (worktree / "rust-mvp/tests/addition.rs").exists()
    call(route + "/review", {"proposal": proposal["id"], "approve": True})
    assert "a + b" in (worktree / "rust-mvp/src/lib.rs").read_text(encoding="utf-8")
    assert (worktree / "rust-mvp/tests/addition.rs").is_file()
    assert source.read_text(encoding="utf-8") == original
    assert not (crate / "tests" / "addition.rs").exists()

    _, other_route = new_task("Prueba para cancelar")
    run = call(other_route + "/agent", {"allow_cargo": True})
    call(other_route + "/cancel-test", {"check": run["check"]})
    cancelled = wait(other_route)
    assert cancelled["check"]["state"] == "cancelled", cancelled
    assert cancelled["proposal"]["state"] == "failed", cancelled


def resumed_agent_reply(provider, history, objective):
    source = "rust-mvp/src/lib.rs"
    step = (len(history) - 1) // 2
    provider.restart_turns.append((objective, step))
    if step == 0:
        return {"action": "read", "path": source}
    if step == 1:
        return {"action": "edit", "path": source,
                "text": "pub fn sum_values(a: i32, b: i32) -> i32 { a + b }\n"}
    if objective == "Reinicio forzado":
        time.sleep(3)
        return {"action": "blocked", "reason": "Fixture"}
    if step == 2:
        marker = json.dumps(str(provider.cargo_marker), ensure_ascii=False)
        return {"action": "edit", "path": "rust-mvp/tests/resumed.rs", "text":
                "#[test] fn resumed() {\n"
                f"  let marker = {marker};\n"
                "  if std::fs::OpenOptions::new().write(true).create_new(true).open(marker).is_ok() {\n"
                "      std::thread::sleep(std::time::Duration::from_secs(90));\n"
                "  }\n"
                "  assert_eq!(orq_preview::sum_values(4, 3), 7);\n"
                "}\n"}
    if step == 3:
        return {"action": "test"}
    result = json.loads(history[-1]["content"])["action_result"]
    assert step == 4 and result["status"] == "passed" and "test resumed ... ok" in result["output"]
    return {"action": "finish", "summary": "El cambio pasó tras reanudar Cargo."}


def check_agent_restart(executable, root, project, provider):
    directory = root / "resume-data"
    provider.cargo_marker = root / "cargo-running"
    provider.restart_turns = []
    nonce = "resume-test-" + secrets.token_urlsafe(24)
    daemon = None

    def start():
        nonlocal daemon, base, token
        daemon = subprocess.Popen(
            [str(executable), "--no-browser", "--port", "0", "--data", str(directory),
             "--opencode-url", "http://127.0.0.1:" + str(provider.server_address[1])],
            env={**os.environ, "ORQUESTOR_PARENT_TOKEN": nonce},
            stdout=subprocess.PIPE, text=True, encoding="utf-8",
        )
        base = daemon.stdout.readline().strip().removeprefix("Panel: ")
        token = daemon.stdout.readline().strip().removeprefix("Token del panel: ")
        assert base.startswith("http://127.0.0.1:") and token

    def call(path, payload=None):
        request = urllib.request.Request(
            base + "/api" + path,
            data=None if payload is None else json.dumps(payload).encode(),
            headers={"Authorization": "Bearer " + token, "Content-Type": "application/json"},
        )
        with urllib.request.urlopen(request, timeout=10) as response:
            return json.load(response)

    def rejects(path, payload, code):
        try:
            call(path, payload)
        except HTTPError as error:
            assert error.code == code, (path, error.code, code)
        else:
            raise AssertionError((path, code))

    def wait_for(predicate):
        for _ in range(600):
            result = predicate()
            if result:
                return result
            time.sleep(0.1)
        raise AssertionError("agent did not reach the expected restart state")

    def task(objective):
        entry = call("/workbench/improvements", {"repository": str(project),
                     "objective": objective, "acceptance": "La suma y su prueba pasan."})
        path = "/workbench/improvements/" + entry["id"]
        run = call(path + "/agent", {"allow_cargo": True})
        return Path(entry["directory"]), path, run

    base = token = None
    try:
        start()
        call("/model", {"model": "fixture"})
        copy, path, run = task("Reinicio durante Cargo")
        wait_for(provider.cargo_marker.is_file)
        call("/local/shutdown", {"nonce": nonce})
        assert daemon.wait(timeout=28) == 0
        start()
        interrupted = call(path)
        assert interrupted["proposal"]["resumable"] and interrupted["check"]["state"] == "interrupted"
        request = {"proposal": run["id"], "allow_cargo": True}
        rejects(path + "/agent/resume", {**request, "allow_cargo": False}, 400)
        rejects(path + "/agent", {"allow_cargo": True}, 409)
        assert call(path + "/agent/resume", request) == run

        def finished():
            view = call(path)
            return view if view["check"]["state"] != "running" else None

        resumed = wait_for(finished)
        assert resumed["check"]["state"] == "passed" and resumed["proposal"]["state"] == "pending", resumed
        assert resumed["check"]["output"].count("Cargo test · intento 1") == 2
        assert [step for name, step in provider.restart_turns if name == "Reinicio durante Cargo"] == list(range(5))
        assert not (copy / "rust-mvp/tests/resumed.rs").exists()
        call(path + "/review", {"proposal": run["id"], "approve": True})
        assert (copy / "rust-mvp/tests/resumed.rs").is_file()

        copy, path, run = task("Reinicio forzado")
        wait_for(lambda: ("Reinicio forzado", 2) in provider.restart_turns)
        daemon.kill()
        daemon.wait(timeout=10)
        start()
        assert call(path)["proposal"]["resumable"]
        assert not call(path)["proposal"]["changes"]
        subprocess.run(["git", "-C", str(copy), "-c", "user.name=Fixture",
                        "-c", "user.email=fixture@example.invalid", "-c", "commit.gpgsign=false",
                        "commit", "--allow-empty", "-qm", "Otro commit"], check=True)
        rejects(path + "/agent/resume", {"proposal": run["id"], "allow_cargo": True}, 409)
        assert call(path)["proposal"]["resumable"]
        call(path + "/agent/discard", {"proposal": run["id"]})
        discarded = call(path)["proposal"]
        assert discarded["state"] == "discarded" and not discarded["resumable"]
    finally:
        if daemon is not None and daemon.poll() is None:
            daemon.kill()
            daemon.wait(timeout=10)


def profile_agent_reply(history, profile):
    step = (len(history) - 1) // 2
    source = "sum.cjs" if profile == "Node" else "calculator.py"
    fixed = "module.exports = (a, b) => a + b;\n" if profile == "Node" else "def total(a, b):\n    return a + b\n"
    if step in (2, 4):
        result = json.loads(history[-1]["content"])["action_result"]
        assert result["status"] == ("failed" if step == 2 else "passed"), result
    return [
        {"action":"read", "path":source},
        {"action":"test"},
        {"action":"edit", "path":source, "text":fixed},
        {"action":"test"},
        {"action":"finish", "summary":"La prueba pasa después de corregir la suma."},
    ][step]


def check_agent_profiles(call, root):
    fixtures = [
        ("Node", "npm test", None, {
            "package.json": '{"scripts":{"test":"node --test"}}',
            "sum.cjs": "module.exports = (a, b) => a - b;\n",
            "sum.test.cjs": "require('node:test')('sum', () => require('node:assert/strict').equal(require('./sum.cjs')(5, 3), 8));\n",
        }, "sum.cjs", "a + b"),
        ("Python", "Python unittest", "unittest", {
            "calculator.py": "def total(a, b):\n    return a - b\n",
            "tests/test_calculator.py": "import unittest\nfrom calculator import total\nclass TestSum(unittest.TestCase):\n    def test_sum(self): self.assertEqual(total(5, 3), 8)\n",
        }, "calculator.py", "a + b"),
    ]
    for profile, command, choice, files, source, expected in fixtures:
        repo = root / (profile + " fixture")
        repo.mkdir()
        for name, content in files.items():
            target = repo / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(content, encoding="utf-8")
        git = ["git", "-C", str(repo)]
        subprocess.run([*git, "init", "-q"], check=True)
        subprocess.run([*git, "add", "."], check=True)
        subprocess.run([*git, "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                        "-c", "commit.gpgsign=false", "commit", "-qm", "Base"], check=True)
        task = call("/workbench/improvements", {"repository": str(repo), "objective": f"Perfil {profile}",
                    "acceptance": "La prueba de suma pasa.", "test_profile": choice})
        path = "/workbench/improvements/" + task["id"]
        assert call(path)["test"]["command"] == command
        call(path + "/agent", {"allow_tests": True})
        for _ in range(600):
            result = call(path)
            if result["check"]["state"] != "running":
                break
            time.sleep(0.1)
        assert result["check"]["state"] == "passed", result
        assert f"Resultado de {command}: failed" in result["check"]["output"]
        assert f"Resultado de {command}: passed" in result["check"]["output"]
        copy = Path(task["directory"])
        assert (copy / source).read_text(encoding="utf-8") == files[source]
        call(path + "/review", {"proposal": result["proposal"]["id"], "approve": True})
        assert expected in (copy / source).read_text(encoding="utf-8")
        assert (repo / source).read_text(encoding="utf-8") == files[source]


def check(executable):
    with Fixture(("127.0.0.1", 0), SshHandler) as ssh, tempfile.TemporaryDirectory(
        prefix="Orquestrator SSH "
    ) as directory, ThreadingHTTPServer(("127.0.0.1", 0), ModelFixture) as provider:
        ssh.host_key = paramiko.RSAKey.generate(2048)
        ssh.password = "päss-" + secrets.token_urlsafe(20)
        ssh.auth_attempts = []
        threading.Thread(target=ssh.serve_forever, daemon=True).start()

        root = Path(directory)
        copied = root / executable.name
        shutil.copy2(executable, copied)
        data = root / "data"
        ssh.project = root / "project"
        ssh.project.mkdir()
        provider.prompts = []
        provider.relinks = 0
        threading.Thread(target=provider.serve_forever, daemon=True).start()
        try:
            with subprocess.Popen(
                [str(copied), "--no-browser", "--port", "0", "--data", str(data),
                 "--opencode-url", "http://127.0.0.1:" + str(provider.server_address[1])],
                stdout=subprocess.PIPE, text=True, encoding="utf-8",
            ) as daemon:
                try:
                    base = daemon.stdout.readline().strip().removeprefix("Panel: ")
                    token = daemon.stdout.readline().strip().removeprefix("Token del panel: ")

                    def call(path, payload=None):
                        request = urllib.request.Request(
                            base + "/api" + path,
                            data=None if payload is None else json.dumps(payload).encode(),
                            headers={"Authorization": "Bearer " + token,
                                     "Content-Type": "application/json"},
                        )
                        with urllib.request.urlopen(request, timeout=25) as response:
                            return json.load(response)

                    def post(path, payload):
                        return call("/servers" + path, payload)

                    endpoint = {"host": "127.0.0.1", "port": ssh.server_address[1], "jump": None}
                    candidate = post("/discover-key", endpoint)
                    assert not ssh.auth_attempts, "host discovery tried password authentication"
                    entry = {**endpoint, "name": "Fixture", "username": "tester",
                             "host_key": candidate["key"]}
                    server = post("", entry)
                    path = "/" + server["id"] + "/test"
                    result = post(path, {"password": ssh.password})
                    assert result["last_test"] == "ok", ("correct password", result["last_test"])
                    assert ssh.auth_attempts == [("tester", ssh.password)], "credential delivery"
                    assert "password" not in result
                    patches = post("/" + server["id"] + "/patches", {"password": ssh.password})
                    assert patches["inventory"]["ubuntu"] == "noble", "SSH script result"
                    assert patches["inventory"]["total"] == 0
                    assert "password" not in patches
                    if sys.platform == "linux":
                        check_workspace(call, ssh, provider, server)
                    check_local_improvement(call, provider, ssh.project)
                    check_task_proposal(call, ssh.project)
                    check_local_agent(call, ssh.project)
                    check_agent_profiles(call, root)
                    result = post(path, {"password": "incorrecta"})
                    assert result["last_test"] == "authentication", ("incorrect password", result["last_test"])
                    attempts = len(ssh.auth_attempts)
                    result = post(path, {})
                    assert result["last_test"] == "authentication", ("omitted password", result["last_test"])
                    assert len(ssh.auth_attempts) == attempts, "a previous password was reused"
                    another_key = paramiko.RSAKey.generate(2048)
                    entry["host_key"] = f"{another_key.get_name()} {another_key.get_base64()}"
                    post("/" + server["id"], entry)
                    result = post(path, {"password": ssh.password})
                    assert result["last_test"] == "host_key", ("changed host key", result["last_test"])
                    assert len(ssh.auth_attempts) == attempts, "sent password to unverified host"
                finally:
                    daemon.terminate()
            check_agent_restart(copied, root, ssh.project, provider)
        finally:
            ssh.shutdown()
            provider.shutdown()
        for file in data.iterdir():
            if file.is_file():
                assert ssh.password.encode() not in file.read_bytes(), "secret persisted"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("daemon", type=Path)
    check(parser.parse_args().daemon.resolve())
    print("OpenSSH: password accepted, denial classified, unverified host blocked, no persistence.")
    print("Local agent: resumed interrupted Cargo, recovered after forced shutdown, rejected a changed commit.")
    print("Test profiles: npm and unittest fixed a failing test in an isolated copy.")
