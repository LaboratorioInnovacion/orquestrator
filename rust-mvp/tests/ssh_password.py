"""Exercise the actual system OpenSSH client with a throwaway loopback server."""
import argparse
import json
import secrets
import shutil
import socketserver
import subprocess
import tempfile
import threading
import time
import urllib.request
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
                        received = channel.makefile("rb").read(16384)
                        if b"import apt_pkg" not in received:
                            channel.send_exit_status(1)
                            return
                        report = {"ubuntu": "noble", "oldest_index": 1735689600,
                                  "total": 0, "packages": []}
                        channel.sendall(("ORQ_PATCHES_V1 " + json.dumps(report) + "\n").encode())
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


def check(executable):
    with Fixture(("127.0.0.1", 0), SshHandler) as ssh, tempfile.TemporaryDirectory(
        prefix="Orquestrator SSH "
    ) as directory:
        ssh.host_key = paramiko.RSAKey.generate(2048)
        ssh.password = "päss-" + secrets.token_urlsafe(20)
        ssh.auth_attempts = []
        threading.Thread(target=ssh.serve_forever, daemon=True).start()

        root = Path(directory)
        copied = root / executable.name
        shutil.copy2(executable, copied)
        data = root / "data"
        try:
            with subprocess.Popen(
                [str(copied), "--no-browser", "--port", "0", "--data", str(data),
                 "--opencode-url", "http://127.0.0.1:1"],
                stdout=subprocess.PIPE, text=True, encoding="utf-8",
            ) as daemon:
                try:
                    base = daemon.stdout.readline().strip().removeprefix("Panel: ")
                    token = daemon.stdout.readline().strip().removeprefix("Token del panel: ")

                    def post(path, payload):
                        request = urllib.request.Request(
                            base + "/api/servers" + path, data=json.dumps(payload).encode(),
                            headers={"Authorization": "Bearer " + token,
                                     "Content-Type": "application/json"},
                        )
                        with urllib.request.urlopen(request, timeout=25) as response:
                            return json.load(response)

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
        finally:
            ssh.shutdown()
        for file in data.iterdir():
            if file.is_file():
                assert ssh.password.encode() not in file.read_bytes(), "secret persisted"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("daemon", type=Path)
    check(parser.parse_args().daemon.resolve())
    print("OpenSSH: password accepted, denial classified, unverified host blocked, no persistence.")
