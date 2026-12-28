use super::editor;
use crate::{Api, bad};
use serde::Serialize;
use std::path::Path;
use tokio::process::Command;

const UNITTEST: &str = r#"
import sys
import unittest
from pathlib import Path

start = "tests" if Path("tests").is_dir() else "."
suite = unittest.defaultTestLoader.discover(start)
if suite.countTestCases() == 0:
    print("No se encontraron pruebas de unittest.", file=sys.stderr)
    sys.exit(1)
sys.exit(0 if unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful() else 1)
"#;

#[derive(Clone, Copy)]
pub(super) enum TestCommand {
    Cargo(&'static str),
    Npm,
    Unittest,
    Pytest,
}

#[derive(Serialize)]
pub(super) struct TestProfile {
    command: &'static str,
}

pub(super) fn requested(value: Option<&str>) -> Api<Option<&str>> {
    match value {
        None | Some("auto") => Ok(None),
        Some("cargo" | "npm" | "unittest" | "pytest") => Ok(value),
        _ => Err(bad("Elegí un perfil de pruebas válido.")),
    }
}

pub(super) fn resolve(directory: &Path, preference: Option<&str>) -> Api<TestCommand> {
    let root = directory
        .to_str()
        .ok_or_else(|| bad("La ruta de la copia no es UTF-8."))?;
    let file = |name| {
        editor::resolve(root, name)
            .ok()
            .filter(|path| path.is_file())
    };
    let cargo = || {
        ["rust-mvp/Cargo.toml", "Cargo.toml"]
            .into_iter()
            .find(|path| file(path).is_some())
            .map(TestCommand::Cargo)
    };
    let npm = || {
        let path = file("package.json")?;
        let (bytes, _) = editor::read(&path).ok()?;
        let manifest: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        manifest["scripts"]["test"]
            .as_str()
            .filter(|script| !script.trim().is_empty())?;
        Some(TestCommand::Npm)
    };
    match requested(preference)? {
        Some("cargo") => {
            cargo().ok_or_else(|| bad("Cargo necesita Cargo.toml en la raíz o en rust-mvp."))
        }
        Some("npm") => npm().ok_or_else(|| bad("npm necesita un package.json con el script test.")),
        Some("unittest") => Ok(TestCommand::Unittest),
        Some("pytest") => Ok(TestCommand::Pytest),
        _ => cargo()
            .or_else(npm)
            .or_else(|| {
                (["pyproject.toml", "setup.py", "setup.cfg"]
                    .into_iter()
                    .any(|path| file(path).is_some())
                    || python_tests(root))
                .then_some(TestCommand::Unittest)
            })
            .ok_or_else(|| bad("Sin perfil de pruebas detectado. Elegí uno al crear la tarea.")),
    }
}

fn python_tests(root: &str) -> bool {
    ["", "tests"].into_iter().any(|relative| {
        editor::resolve(root, relative)
            .ok()
            .and_then(|dir| std::fs::read_dir(dir).ok())
            .is_some_and(|entries| {
                entries.take(256).filter_map(Result::ok).any(|entry| {
                    entry.file_type().is_ok_and(|kind| kind.is_file())
                        && entry
                            .file_name()
                            .to_str()
                            .is_some_and(|name| name.starts_with("test") && name.ends_with(".py"))
                })
            })
    })
}

impl TestCommand {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Cargo(_) => "Cargo test",
            Self::Npm => "npm test",
            Self::Unittest => "Python unittest",
            Self::Pytest => "Python pytest",
        }
    }

    pub(super) fn profile(self) -> TestProfile {
        TestProfile {
            command: self.label(),
        }
    }

    pub(super) fn validate(self, directory: &Path) -> Api<()> {
        match self {
            Self::Cargo(manifest) => {
                let root = directory
                    .to_str()
                    .ok_or_else(|| bad("La ruta de la copia no es UTF-8."))?;
                if !editor::resolve(root, manifest).is_ok_and(|file| file.is_file()) {
                    return Err(bad("El manifiesto de Cargo cambió o no está disponible."));
                }
            }
            Self::Npm => {
                resolve(directory, Some("npm"))?;
            }
            Self::Unittest | Self::Pytest => {}
        }
        Ok(())
    }

    pub(super) fn command(self, target: &Path) -> Command {
        match self {
            Self::Cargo(manifest) => {
                let mut command = Command::new("cargo");
                command
                    .args(["test", "--locked", "--manifest-path", manifest])
                    .env("CARGO_TERM_COLOR", "never")
                    .env("CARGO_TARGET_DIR", target);
                command
            }
            Self::Npm => {
                #[cfg(windows)]
                let mut command = {
                    let mut command = Command::new("cmd.exe");
                    command.args(["/d", "/c", "npm.cmd"]);
                    command
                };
                #[cfg(not(windows))]
                let mut command = Command::new("npm");
                command.arg("test").env("NO_COLOR", "1");
                command
            }
            Self::Unittest | Self::Pytest => {
                let mut command = Command::new(if cfg!(windows) { "python" } else { "python3" });
                command.args(["-B", "-u"]).env("PYTHONIOENCODING", "utf-8");
                match self {
                    Self::Unittest => {
                        command.args(["-c", UNITTEST]);
                    }
                    _ => {
                        command.args(["-m", "pytest", "-q", "--color=no"]);
                    }
                }
                command
            }
        }
    }
}
