import base64
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

HELPER = Path(__file__).resolve().parents[1] / "src/servers/workspace.py"


@unittest.skipUnless(sys.platform == "linux", "El directorio remoto usa APIs de Linux.")
class WorkspaceTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.file = self.root / "archivo [1].txt"
        self.original = b"\xef\xbb\xbfbase\r\n"
        self.file.write_bytes(self.original)
        self.git("init", "-q")
        self.git("--literal-pathspecs", "add", "--", self.file.name)

    def git(self, *args):
        subprocess.run(["git", "-C", str(self.root), *args], check=True)

    def request(self, kind, path="", **values):
        data = {"directory": str(self.root), "path": path, "operation": {"kind": kind, **values}}
        payload = base64.b64encode(json.dumps(data).encode()).decode()
        output = subprocess.check_output(
            [sys.executable, "-I", "-"],
            input=(f"ORQ_REQUEST = {payload!r}\n" + HELPER.read_text()).encode(),
        )
        return json.loads(output.removeprefix(b"ORQ_WORKSPACE_V1 "))

    def test_editor_preserves_bom_and_crlf_and_never_overwrites_a_stale_draft(self):
        self.assertEqual(self.request("list")["data"]["entries"], [
            {"name": self.file.name, "directory": False},
        ])
        opened = self.request("open", self.file.name)["data"]
        self.assertEqual(opened["text"], "base\n")
        saved = self.request("save", self.file.name, revision=opened["revision"], text="edición\n")["data"]
        self.assertEqual(self.file.read_bytes(), b"\xef\xbb\xbf" + "edición\r\n".encode())
        self.assertIn("+\ufeffedición", self.request("diff", self.file.name, staged=False)["data"]["text"])
        self.file.write_text("cambio externo")
        self.assertEqual(self.request("save", self.file.name, revision=saved["revision"], text="borrador"),
                         {"error": "changed"})
        self.assertEqual(self.file.read_text(), "cambio externo")

    def test_search_and_agent_open_skip_credentials_and_links(self):
        (self.root / "src").mkdir()
        (self.root / "src" / "main.py").write_text("uno\nmarca de prueba\n")
        (self.root / ".env").write_text("marca de prueba")
        (self.root / "server.pem").write_text("marca de prueba")
        (self.root / "enlace.txt").symlink_to(self.root / "src" / "main.py")
        report = self.request("search", query="MARCA DE PRUEBA")["data"]
        self.assertEqual(report["matches"], [
            {"path": "src/main.py", "line": 2, "text": "marca de prueba"},
        ])
        self.assertIn("data", self.request("assistant_open", "src/main.py"))
        for forbidden in (".env", "server.pem", "enlace.txt", "../escape"):
            self.assertIn("error", self.request("assistant_open", forbidden))

    def test_rejects_traversal_links_binary_and_oversized_files(self):
        (self.root / "enlace").symlink_to(self.file)
        (self.root / "binario").write_bytes(b"\x00\xff")
        (self.root / "grande").write_bytes(b"x" * (64 * 1024 + 1))
        for path in ("../otra", ".git/config", "enlace", "binario", "grande"):
            self.assertIn("error", self.request("open", path), path)


if __name__ == "__main__":
    unittest.main()
