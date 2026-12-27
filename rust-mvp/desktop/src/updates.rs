use orquestrator_rust::update_config::{Config, lan};
use reqwest::{Url, redirect};
use std::{path::Path, time::Duration};
use tauri::AppHandle;
use tauri_plugin_updater::{Update, UpdaterExt};

const RELEASE_PATH: &str = "/LaboratorioInnovacion/orquestrator/releases/";
const RELEASE_ROOT: &str = "https://github.com/LaboratorioInnovacion/orquestrator/releases";
const WINDOWS_MANIFEST: &str = "orquestrator-windows-x64.json";
const LINUX_MANIFEST: &str = "orquestrator-linux-x64.json";
const WINDOWS_PACKAGE: &str = "orquestrator-windows-x64-setup.exe";
const LINUX_PACKAGE: &str = "orquestrator-linux-x64.AppImage";
const PUBLIC_KEY: Option<&str> = option_env!("ORQUESTRATOR_UPDATE_PUBLIC_KEY");

fn https_host(url: &Url, host: &str) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some(host)
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
}

fn github_release(url: &Url) -> bool {
    https_host(url, "github.com") && url.path().starts_with(RELEASE_PATH)
}

fn official_package(url: &Url, version: &str, package: &str) -> bool {
    github_release(url)
        && url.query().is_none()
        && url.path()
            == format!(
                "{RELEASE_PATH}download/desktop-v{version}/{package}"
            )
}

fn official_redirects() -> redirect::Policy {
    redirect::Policy::custom(|request| {
        let url = request.url();
        if request.previous().len() >= 5 {
            request.error("Demasiadas redirecciones del canal de Orquestrator")
        } else if github_release(url)
            || (request.previous().first().is_some_and(github_release)
                && https_host(url, "release-assets.githubusercontent.com"))
        {
            request.follow()
        } else {
            request.error("Destino fuera de GitHub Releases")
        }
    })
}

pub async fn find(handle: &AppHandle, directory: &Path) -> Result<Option<Update>, String> {
    let local = Config::read(directory)
        .map_err(|_| "La configuración de actualización es inválida.".to_owned())?;
    let appimage = if cfg!(target_os = "linux") {
        let path = std::env::var_os("APPIMAGE").map(std::path::PathBuf::from);
        let Some(path) = path.filter(|path| path.is_absolute() && path.is_file()) else {
            return Err("Para actualizar desde la app en Linux, abrí Orquestrator desde su AppImage.".into());
        };
        Some(path)
    } else {
        None
    };
    let (manifest, package) = if cfg!(target_os = "linux") {
        (LINUX_MANIFEST, LINUX_PACKAGE)
    } else {
        (WINDOWS_MANIFEST, WINDOWS_PACKAGE)
    };
    let (url, key, error_message) = if let Some(config) = local.as_ref() {
        (
            config.validate()?,
            config.public_key.trim(),
            "No se pudo consultar el servidor de actualizaciones de la red local.",
        )
    } else {
        let Some(key) = PUBLIC_KEY.filter(|key| {
            cfg!(all(any(target_os = "windows", target_os = "linux"), target_arch = "x86_64")) && !key.trim().is_empty()
        }) else {
            return Err("Esta compilación no tiene un canal oficial de actualizaciones. Podés configurar un servidor de tu red local.".to_owned());
        };
        (
            Url::parse(&format!("{RELEASE_ROOT}/latest/download/{manifest}")).map_err(|error| error.to_string())?,
            key.trim(),
            "No se pudo consultar el canal oficial de Orquestrator en GitHub.",
        )
    };

    let mut builder = handle.updater_builder().pubkey(key);
    if let Some(path) = appimage {
        builder = builder.executable_path(path);
    }
    let use_lan = local.is_some();
    if use_lan {
        builder = builder.no_proxy();
    }
    let updater = builder
        .configure_client(move |client| {
            let policy = if use_lan {
                redirect::Policy::none()
            } else {
                official_redirects()
            };
            client.redirect(policy)
        })
        .timeout(Duration::from_secs(45))
        .endpoints(vec![url.clone()])
        .map_err(|error| error.to_string())?
        .build()
        .map_err(|error| error.to_string())?;

    let update = updater
        .check()
        .await
        .map_err(|_| error_message.to_owned())?;
    if let Some(update) = &update {
        let valid = if use_lan {
            lan(&update.download_url) && update.download_url.origin() == url.origin()
        } else {
            official_package(&update.download_url, &update.version, package)
        };
        if !valid {
            return Err(
                "La descarga indicada no pertenece al canal de actualización configurado.".into(),
            );
        }
    }
    Ok(update)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_official_packages_to_the_release_and_version() {
        let root = "https://github.com/LaboratorioInnovacion/orquestrator/releases";
        let package = |path: &str| Url::parse(&format!("{root}/{path}")).unwrap();
        let valid = package("download/desktop-v0.2.1/orquestrator-windows-x64-setup.exe");
        assert!(official_package(&valid, "0.2.1", WINDOWS_PACKAGE));
        assert!(!official_package(&valid, "0.2.0", WINDOWS_PACKAGE));
        for path in [
            "download/desktop-v0.2.1/other.exe",
            "download/desktop-v0.2.1/orquestrator-windows-x64-setup.exe?param=1",
            "latest/download/orquestrator-windows-x64-setup.exe",
        ] {
            assert!(!official_package(&package(path), "0.2.1", WINDOWS_PACKAGE));
        }
        let linux = package("download/desktop-v0.2.1/orquestrator-linux-x64.AppImage");
        assert!(official_package(&linux, "0.2.1", LINUX_PACKAGE));
        assert!(!official_package(&linux, "0.2.1", WINDOWS_PACKAGE));
        assert!(!github_release(
            &Url::parse(
                "https://github.com.example/LaboratorioInnovacion/orquestrator/releases/latest"
            )
            .unwrap()
        ));
    }
}
