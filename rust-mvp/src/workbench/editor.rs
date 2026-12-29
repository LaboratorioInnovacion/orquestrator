use super::{editor_directory, local_directory, require_live};
use crate::{Api, ApiError, App, bad, conflict, missing, unavailable};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    routing::post,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fmt::Write as _,
    fs, io,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

const FILE_LIMIT: usize = 512 * 1024;
const LIST_LIMIT: usize = 500;
pub(super) static WRITES: Mutex<()> = Mutex::new(());

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Location {
    directory: String,
    path: String,
    session: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Save {
    directory: String,
    path: String,
    revision: String,
    text: String,
    session: Option<String>,
}

#[derive(Serialize)]
struct Entry {
    name: String,
    directory: bool,
}

#[derive(Serialize)]
struct Listing {
    entries: Vec<Entry>,
    truncated: bool,
}

#[derive(Serialize)]
pub(crate) struct Document {
    pub text: String,
    pub revision: String,
    pub(super) newline: &'static str,
    pub writable: bool,
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/workbench/files", post(list))
        .route("/workbench/file", post(open).put(save))
        .layer(DefaultBodyLimit::max(FILE_LIMIT * 6 + 8192))
}

pub(super) fn safe_component(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.eq_ignore_ascii_case(".git")
        && !name.eq_ignore_ascii_case(".jj")
        && !name.ends_with(['.', ' '])
        && !name.contains(['\\', ':'])
        && !name.chars().any(char::is_control)
}

fn path_error(error: io::Error) -> ApiError {
    if error.kind() == io::ErrorKind::NotFound {
        missing()
    } else {
        unavailable("No se pudo acceder al archivo o carpeta. Revisá sus permisos.")
    }
}

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // NTFS reparse points include junctions and symbolic links.
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

pub(super) fn resolve(directory: &str, relative: &str) -> Api<PathBuf> {
    resolve_at(directory, relative, false)
}

fn resolve_at(directory: &str, relative: &str, bound: bool) -> Api<PathBuf> {
    if directory.trim().is_empty() || relative.len() > 4096 {
        return Err(bad(
            "Elegí una carpeta local y una ruta válida dentro del proyecto.",
        ));
    }
    let root = local_directory(Some(directory))?
        .canonicalize()
        .map_err(path_error)?;
    if bound && root.as_os_str() != Path::new(directory).as_os_str() {
        return Err(conflict("Cambió la ubicación de la carpeta vinculada."));
    }
    if root.components().any(|part| {
        part.as_os_str().to_str().is_some_and(|name| {
            name.eq_ignore_ascii_case(".git") || name.eq_ignore_ascii_case(".jj")
        })
    }) {
        return Err(bad("Elegí una carpeta fuera de los datos internos de Git."));
    }
    let mut path = root.clone();
    if !relative.is_empty() {
        for part in relative.split('/') {
            if !safe_component(part) {
                return Err(bad(
                    "La ruta debe estar dentro del proyecto y fuera de los datos internos de Git.",
                ));
            }
            path.push(part);
            let metadata = fs::symlink_metadata(&path).map_err(path_error)?;
            if is_link(&metadata) {
                return Err(bad("El editor no sigue enlaces ni uniones de carpetas."));
            }
        }
    }
    let canonical = path.canonicalize().map_err(path_error)?;
    let relative = canonical
        .strip_prefix(root)
        .map_err(|_| bad("La ruta está fuera del proyecto."))?;
    if relative
        .components()
        .any(|part| !part.as_os_str().to_str().is_some_and(safe_component))
    {
        return Err(bad(
            "La ruta resuelta apunta a datos internos o no es compatible.",
        ));
    }
    Ok(canonical)
}

pub(super) async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Api<T> + Send + 'static) -> Api<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| unavailable("No se pudo completar la operación del editor."))?
}

async fn list(State(app): State<Arc<App>>, Json(input): Json<Location>) -> Api<Json<Listing>> {
    require_live(&app)?;
    let directory = editor_directory(&app, input.session.as_deref(), input.directory).await?;
    blocking(move || {
        let path = resolve_at(&directory, &input.path, input.session.is_some())?;
        let mut entries = Vec::new();
        for item in fs::read_dir(path).map_err(path_error)? {
            let item = item.map_err(path_error)?;
            let Ok(name) = item.file_name().into_string() else {
                continue;
            };
            if !safe_component(&name) {
                continue;
            }
            let Ok(metadata) = fs::symlink_metadata(item.path()) else {
                continue;
            };
            if !is_link(&metadata) && (metadata.is_dir() || metadata.is_file()) {
                entries.push(Entry {
                    name,
                    directory: metadata.is_dir(),
                });
            }
        }
        entries.sort_unstable_by(|a, b| {
            b.directory
                .cmp(&a.directory)
                .then_with(|| a.name.cmp(&b.name))
        });
        let truncated = entries.len() > LIST_LIMIT;
        entries.truncate(LIST_LIMIT);
        Ok(Json(Listing { entries, truncated }))
    })
    .await
}

pub(super) fn read(path: &Path) -> Api<(Vec<u8>, fs::Permissions)> {
    let metadata = fs::symlink_metadata(path).map_err(path_error)?;
    if !metadata.is_file() || is_link(&metadata) {
        return Err(bad("El editor solo admite archivos de texto normales."));
    }
    if metadata.len() > FILE_LIMIT as u64 {
        return Err(bad("El editor admite archivos de hasta 512 KiB."));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(path_error)?
        .take(FILE_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(path_error)?;
    if bytes.len() > FILE_LIMIT {
        return Err(bad("El editor admite archivos de hasta 512 KiB."));
    }
    Ok((bytes, metadata.permissions()))
}

fn revision(bytes: &[u8]) -> String {
    let mut hash = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(&mut hash, "{byte:02x}").expect("hash hexadecimal");
    }
    hash
}

pub(super) fn document(bytes: &[u8], permissions: &fs::Permissions) -> Api<Document> {
    let text = std::str::from_utf8(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
        .map_err(|_| bad("El archivo no es texto UTF-8."))?;
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n'))
    {
        return Err(bad(
            "El archivo contiene datos binarios o caracteres de control.",
        ));
    }
    let crlf = text.matches("\r\n").count();
    let lf = text.matches('\n').count();
    let cr = text.matches('\r').count();
    let newline = if crlf > 0 && lf == crlf && cr == crlf {
        "CRLF"
    } else if cr > 0 {
        "mixed"
    } else {
        "LF"
    };
    Ok(Document {
        text: text.replace("\r\n", "\n").replace('\r', "\n"),
        revision: revision(bytes),
        newline,
        writable: !permissions.readonly(),
    })
}

async fn open(State(app): State<Arc<App>>, Json(input): Json<Location>) -> Api<Json<Document>> {
    require_live(&app)?;
    let directory = editor_directory(&app, input.session.as_deref(), input.directory).await?;
    Ok(Json(
        open_file_at(directory, input.path, input.session.is_some()).await?,
    ))
}

pub(crate) async fn proposal_directory(directory: String) -> Api<String> {
    blocking(move || {
        let root = resolve(&directory, "")?;
        if root.components().any(|part| {
            part.as_os_str().to_str().is_some_and(|name| {
                [".ssh", ".gnupg", ".aws", ".kube", ".codex"]
                    .iter()
                    .any(|reserved| name.eq_ignore_ascii_case(reserved))
            })
        }) {
            return Err(bad(
                "Elegí una carpeta de proyecto fuera de los almacenes de credenciales.",
            ));
        }
        root.into_os_string()
            .into_string()
            .map_err(|_| bad("La carpeta del proyecto no es UTF-8."))
    })
    .await
}

pub(crate) async fn open_file(directory: String, path: String) -> Api<Document> {
    open_file_at(directory, path, false).await
}

async fn open_file_at(directory: String, path: String, bound: bool) -> Api<Document> {
    blocking(move || {
        let file = resolve_at(&directory, &path, bound)?;
        let (bytes, permissions) = read(&file)?;
        document(&bytes, &permissions)
    })
    .await
}

async fn save(State(app): State<Arc<App>>, Json(input): Json<Save>) -> Api<Json<Document>> {
    require_live(&app)?;
    let directory = editor_directory(&app, input.session.as_deref(), input.directory).await?;
    Ok(Json(
        save_file_at(
            directory,
            input.path,
            input.revision,
            input.text,
            input.session.is_some(),
        )
        .await?,
    ))
}

pub(crate) async fn save_file(
    directory: String,
    relative: String,
    expected: String,
    text: String,
) -> Api<Document> {
    save_file_at(directory, relative, expected, text, false).await
}

async fn save_file_at(
    directory: String,
    relative: String,
    expected: String,
    text: String,
    bound: bool,
) -> Api<Document> {
    blocking(move || {
        let _write = WRITES.lock().unwrap();
        let changed = || conflict("El archivo cambió en disco. Copiá tu borrador o recargá la versión del disco para reconciliar los cambios.");
        let path = resolve_at(&directory, &relative, bound)?;
        let (before, permissions) = read(&path)?;
        if expected != revision(&before) {
            return Err(changed());
        }
        let existing = document(&before, &permissions)?;
        if !existing.writable {
            return Err(bad("El archivo está marcado como de solo lectura."));
        }
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        if normalized == existing.text {
            return Ok(existing);
        }
        let mut bytes = if before.starts_with(b"\xef\xbb\xbf") {
            b"\xef\xbb\xbf".to_vec()
        } else {
            Vec::new()
        };
        if existing.newline == "CRLF" {
            bytes.extend(normalized.replace('\n', "\r\n").as_bytes());
        } else {
            bytes.extend(normalized.as_bytes());
        }
        if bytes.len() > FILE_LIMIT {
            return Err(bad("El archivo guardado supera los 512 KiB."));
        }
        let result = document(&bytes, &permissions)?;
        let parent = path.parent().ok_or_else(|| bad("La ruta del archivo no tiene carpeta."))?;
        let mut scratch = tempfile::NamedTempFile::new_in(parent).map_err(path_error)?;
        scratch.write_all(&bytes).map_err(path_error)?;
        scratch.as_file().set_permissions(permissions).map_err(path_error)?;
        scratch.as_file().sync_all().map_err(path_error)?;
        let current = resolve_at(&directory, &relative, bound)?;
        if current != path || read(&current)?.0 != before {
            return Err(changed());
        }
        scratch.persist(current).map_err(|err| path_error(err.error))?;
        Ok(result)
    }).await
}
