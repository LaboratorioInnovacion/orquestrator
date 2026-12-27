"""Fixed SSH action. Clone into a new directory under the remote user's home."""
import os
from pathlib import Path
import signal
import subprocess
import sys


def run_git(arguments, cwd, environment, timeout):
    with subprocess.Popen(
        [
            "/usr/bin/git",
            "-c", "core.hooksPath=/dev/null",
            "-c", "core.fsmonitor=false",
            "-c", "protocol.allow=never",
            "-c", "protocol.https.allow=always",
            "-c", "http.followRedirects=false",
            *arguments,
        ],
        cwd=cwd,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        env=environment,
        start_new_session=True,
    ) as git:
        try:
            return git.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            try:
                os.killpg(git.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            git.wait()
            sys.exit(55)


def clone(options):
    base = Path.home().resolve() / "orquestrator-repos"
    try:
        base.mkdir(mode=0o700, exist_ok=True)
        if base.is_symlink() or not base.is_dir():
            sys.exit(52)
        destination = base / options["folder"]
        destination.mkdir(mode=0o700)
    except FileExistsError:
        sys.exit(51)
    except OSError:
        sys.exit(52)

    completed = False
    try:
        environment = dict(os.environ, GIT_TERMINAL_PROMPT="0", GCM_INTERACTIVE="Never")
        # Fetch with the remote account's credential helper, without populating the worktree.
        if run_git(
            [
                "clone", "--no-checkout", "--no-recurse-submodules", "--single-branch",
                "--branch", options["branch"], "--", options["repository"], str(destination),
            ],
            base, environment, 32,
        ) != 0:
            sys.exit(54)

        # Materialize files with local checkout only. Site and user filters or hooks
        # must not run while processing attributes from the downloaded repository.
        checkout_env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
        checkout_env.update(
            GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null",
            GIT_ATTR_NOSYSTEM="1", GIT_TERMINAL_PROMPT="0",
        )
        if run_git(["checkout", "--force", "--quiet"], destination, checkout_env, 7) != 0:
            sys.exit(56)
        completed = True
        print("ORQ_CLONE_V1 OK")
    except FileNotFoundError:
        sys.exit(53)
    except OSError:
        sys.exit(52)
    finally:
        if not completed:
            try:
                destination.rmdir()
            except OSError:
                # Leave a directory with contents intact so the owner can inspect it.
                pass
