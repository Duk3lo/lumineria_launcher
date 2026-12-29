//! Actualización del propio Manager al abrirse.
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::UpdaterExt;

/// Sin red no se retrasa el arranque más que esto.
const CHECK_TIMEOUT: Duration = Duration::from_secs(8);

/// Instala la versión nueva y reinicia. Si no hay ninguna, vuelve sin hacer nada.
#[tauri::command]
pub async fn update_manager(app: AppHandle) -> Result<(), String> {
    if cfg!(debug_assertions) {
        return Ok(());
    }
    let updater = app.updater().map_err(|e| e.to_string())?;
    let Ok(found) = tokio::time::timeout(CHECK_TIMEOUT, updater.check()).await else {
        return Ok(());
    };
    let Some(update) = found.map_err(|e| e.to_string())? else {
        return Ok(());
    };
    if let Err(e) = app.emit("manager-update", &update.version) {
        eprintln!("[actualización] no pude avisar: {e}");
    }
    let package = update
        .download(|_, _| {}, || {})
        .await
        .map_err(|e| e.to_string())?;
    // Windows no deja reemplazar el agente mientras está en marcha.
    crate::stop_local_agent(&app);
    update.install(package).map_err(|e| e.to_string())?;
    app.restart()
}
