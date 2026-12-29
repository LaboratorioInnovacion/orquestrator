"""Helpers for the Orquestrator SSH workspace. Requests arrive as data over stdin."""

import base64
import hashlib
import json
import os
import stat
import subprocess
import uuid

LIMIT = 64 * 1024
MAX_ENTRIES = 200
DIR_FLAGS = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
FILE_FLAGS = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK
BOM = b"\xef\xbb\xbf"


class WorkspaceError(Exception):
    pass


def safe_name(name):
    return (
        bool(name)
        and name.lower() not in (".", "..", ".git", ".jj")
        and len(os.fsencode(name)) <= 255
        and not any(c in "\\:" or ord(c) < 32 or 127 <= ord(c) <= 159
                    or 0xD800 <= ord(c) <= 0xDFFF for c in name)
    )


def descend(parts):
    fd = os.open("/", DIR_FLAGS)
    try:
        for part in parts:
            child = os.open(part, DIR_FLAGS, dir_fd=fd)
            os.close(fd)
            fd = child
        return fd
    except BaseException:
        os.close(fd)
        raise


def list_entries(parent):
    entries = []
    with os.scandir(parent) as listing:
        for entry in listing:
            if not safe_name(entry.name):
                continue
            directory = entry.is_dir(follow_symlinks=False)
            if directory or entry.is_file(follow_symlinks=False):
                entries.append({"name": entry.name, "directory": directory})
                if len(entries) > MAX_ENTRIES:
                    break
    entries.sort(key=lambda entry: (not entry["directory"], entry["name"]))
    return {"entries": entries[:MAX_ENTRIES], "truncated": len(entries) > MAX_ENTRIES, "limit": MAX_ENTRIES}


def assistant_name(name):
    name = name.lower()
    return (
        safe_name(name)
        and not name.startswith(".")
        and name not in {"node_modules", "target", "dist", "vendor", "secrets", "credentials",
                         "id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"}
        and not name.endswith((".pem", ".key", ".p12", ".pfx", ".kdbx", ".env"))
        and not name.startswith(("credentials.", "secrets.", "secret.", "env."))
    )


def assistant_search(parent, query):
    matches = []
    limit = 1200
    checked = 0
    needle = query.casefold()

    def visit(folder, prefix, depth):
        nonlocal checked
        with os.scandir(folder) as entries:
            for entry in entries:
                if checked >= limit or len(matches) >= 20:
                    return True
                checked += 1
                if not assistant_name(entry.name):
                    continue
                if len(prefix) + len(entry.name) > 1000:
                    continue
                path = prefix + entry.name
                try:
                    if entry.is_dir(follow_symlinks=False) and depth < 8:
                        fd = os.open(entry.name, DIR_FLAGS, dir_fd=folder)
                        try:
                            if visit(fd, path + "/", depth + 1):
                                return True
                        finally:
                            os.close(fd)
                    elif entry.is_file(follow_symlinks=False):
                        data, info = read_file(folder, entry.name)
                        text = describe(data, info)["text"]
                        for number, line in enumerate(text.splitlines(), 1):
                            if needle in line.casefold():
                                matches.append({"path": path, "line": number, "text": line[:240]})
                                if len(matches) >= 20:
                                    return True
                except (OSError, WorkspaceError):
                    continue
        return False

    truncated = visit(parent, "", 0)
    return {"matches": matches, "truncated": truncated}


def read_file(parent, name):
    fd = os.open(name, FILE_FLAGS, dir_fd=parent)
    with os.fdopen(fd, "rb") as file:
        info = os.fstat(file.fileno())
        if not stat.S_ISREG(info.st_mode) or info.st_size > LIMIT:
            raise WorkspaceError("file")
        data = file.read(LIMIT + 1)
    if len(data) > LIMIT:
        raise WorkspaceError("file")
    return data, info


def describe(data, info):
    try:
        text = data.decode("utf-8-sig")
    except UnicodeDecodeError:
        raise WorkspaceError("file") from None
    if any((ord(c) < 32 or 127 <= ord(c) <= 159) and c not in "\t\r\n" for c in text):
        raise WorkspaceError("file")
    crlf = text.count("\r\n")
    newline = "LF"
    if crlf and text.count("\n") == text.count("\r") == crlf:
        newline = "CRLF"
    elif "\r" in text:
        newline = "mixed"
    # Atomic replacement needs write access to the directory as well as the file.
    writable = info.st_uid == os.geteuid() and bool(info.st_mode & stat.S_IWUSR)
    return {"text": text.replace("\r\n", "\n").replace("\r", "\n"),
            "revision": hashlib.sha256(data).hexdigest(), "newline": newline, "writable": writable}


def save(parent, name, data, info, operation):
    current = describe(data, info)
    if operation["revision"] != current["revision"]:
        raise WorkspaceError("changed")
    if not current["writable"]:
        raise WorkspaceError("permission")
    text = operation["text"].replace("\r\n", "\n").replace("\r", "\n")
    if text == current["text"]:
        return current
    if current["newline"] == "CRLF":
        text = text.replace("\n", "\r\n")
    new_data = (BOM if data.startswith(BOM) else b"") + text.encode("utf-8")
    if len(new_data) > LIMIT:
        raise WorkspaceError("file")
    result = describe(new_data, info)
    temporary = ".orq-editor-" + uuid.uuid4().hex
    fd = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600, dir_fd=parent)
    try:
        with os.fdopen(fd, "wb") as file:
            file.write(new_data)
            os.fchown(file.fileno(), -1, info.st_gid)
            os.fchmod(file.fileno(), info.st_mode & 0o777)
            file.flush()
            os.fsync(file.fileno())
        before, latest = read_file(parent, name)
        if before != data or (latest.st_ino, latest.st_dev, latest.st_mode, latest.st_uid, latest.st_gid) != (
                info.st_ino, info.st_dev, info.st_mode, info.st_uid, info.st_gid):
            raise WorkspaceError("changed")
        os.replace(temporary, name, src_dir_fd=parent, dst_dir_fd=parent)
    finally:
        try:
            os.unlink(temporary, dir_fd=parent)
        except FileNotFoundError:
            pass
    return result


def diff(root, path, staged):
    command = ["git", "--no-pager", "--no-optional-locks", "--literal-pathspecs",
               "-c", "core.fsmonitor=false", "diff", "--no-ext-diff", "--no-textconv", "--no-color"]
    if staged:
        command.append("--cached")
    command.extend(["--", path])
    with subprocess.Popen(command, cwd=f"/proc/self/fd/{root}", pass_fds=(root,),
                          stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL) as process:
        data = process.stdout.read(LIMIT + 1)
        truncated = len(data) > LIMIT
        if truncated:
            process.kill()
        if process.wait() and not truncated:
            raise WorkspaceError("git")
    return {"text": data[:LIMIT].decode("utf-8", errors="replace"), "truncated": truncated}


def execute(request):
    directory = request["directory"]
    if not directory.startswith("/"):
        raise WorkspaceError("path")
    root_parts = directory.strip("/").split("/")
    path = request["path"]
    parts = path.split("/") if path else []
    if not all(map(safe_name, root_parts + parts)):
        raise WorkspaceError("path")
    operation = request["operation"]
    kind = operation["kind"]
    if kind in ("assistant_open", "search") and not all(map(assistant_name, root_parts + parts)):
        raise WorkspaceError("assistant_path")
    parent = descend(root_parts + (parts if kind in ("list", "search") else parts[:-1]))
    try:
        if kind == "list":
            return list_entries(parent)
        if kind == "search":
            return assistant_search(parent, operation["query"])
        if kind == "diff":
            # Verify that the selected path is a regular file without following links.
            if not stat.S_ISREG(os.stat(parts[-1], dir_fd=parent, follow_symlinks=False).st_mode):
                raise WorkspaceError("path")
            root = descend(root_parts)
            try:
                return diff(root, path, operation["staged"])
            finally:
                os.close(root)
        data, info = read_file(parent, parts[-1])
        if kind in ("open", "assistant_open"):
            result = describe(data, info)
            result["writable"] = result["writable"] and os.access(".", os.W_OK, dir_fd=parent)
            return result
        return save(parent, parts[-1], data, info, operation)
    finally:
        os.close(parent)


try:
    request = json.loads(base64.b64decode(ORQ_REQUEST, validate=True))
    response = {"data": execute(request)}
except WorkspaceError as error:
    response = {"error": str(error)}
except FileNotFoundError:
    response = {"error": "missing"}
except (NotADirectoryError, IsADirectoryError):
    response = {"error": "path"}
except (OSError, UnicodeError):
    response = {"error": "permission"}
print("ORQ_WORKSPACE_V1 " + json.dumps(response, ensure_ascii=False))
