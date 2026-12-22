use orquestrator_rust::update_config::{Config, lan};
use std::{path::Path, time::Duration};
use tauri::AppHandle;
use tauri_plugin_updater::{Update, UpdaterExt};

pub async fn find(handle: &AppHandle, directory: &Path) -> Result<Option<Update>, String> {
    let config = Config::read(directory)
        .map_err(|_| "La configuración de actualización es inválida.".to_owned())?
        .ok_or_else(|| "Configurá el servidor de actualizaciones en la red local.".to_owned())?;
    let url = config.validate()?;
    let updater = handle
        .updater_builder()
        .pubkey(config.public_key.trim())
        .no_proxy()
        .configure_client(|client| client.redirect(reqwest::redirect::Policy::none()))
        .timeout(Duration::from_secs(45))
        .endpoints(vec![url.clone()])
        .map_err(|error| error.to_string())?
        .build()
        .map_err(|error| error.to_string())?;
    if let Some(update) = updater
        .check()
        .await
        .map_err(|_| "No se pudo leer el manifiesto de actualización en la red local.".to_owned())?
    {
        if !lan(&update.download_url) || update.download_url.origin() != url.origin() {
            return Err(
                "El paquete debe estar en el mismo servidor local que el manifiesto.".into(),
            );
        }
        Ok(Some(update))
    } else {
        Ok(None)
    }
}
