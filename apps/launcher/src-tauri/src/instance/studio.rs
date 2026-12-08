//! Estudio elegido por el jugador. Sin elección se usa el catálogo predeterminado.

use crate::error::LauncherError;
use crate::net;
use lumineria_common::studio::{base_url_from_code, Studio};
use serde_json::Value;
use std::path::Path;

const CONFIG_FILE: &str = "launcher_config.json";
const CACHE_FILE: &str = "studio_cache.json";

async fn read_config(base: &Path) -> Value {
    tokio::fs::read_to_string(base.join(CONFIG_FILE))
        .await
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}))
}

/// URL base del estudio elegido, si hay uno.
pub async fn chosen_base(base: &Path) -> Option<String> {
    base_url_from_code(read_config(base).await["studio_url"].as_str()?)
}

/// Primer `studio.json` válido entre las URLs base dadas.
async fn download(bases: &[String]) -> Option<Studio> {
    let urls: Vec<String> = bases.iter().map(|b| format!("{b}/studio.json")).collect();
    let value = net::fetch_json_from_mirrors(net::http_client(), &urls)
        .await
        .ok()?;
    serde_json::from_value::<Studio>(value).ok()?.sanitized()
}

/// Marca a mostrar: la publicada, la última conocida o `None` (la del launcher).
#[tauri::command]
pub async fn fetch_studio(
    app: tauri::AppHandle,
    base_dir: String,
) -> Result<Option<Studio>, LauncherError> {
    let base =
        crate::pathguard::ensure_within_str(&base_dir, &crate::pathguard::allowed_roots(&app))
            .map_err(LauncherError::from)?;
    let bases = match chosen_base(&base).await {
        Some(url) => vec![url],
        None => net::modpacks_api_urls()
            .iter()
            .map(|u| u.trim_end_matches("/modpacks.json").to_string())
            .collect(),
    };
    let cache = base.join(CACHE_FILE);
    if let Some(studio) = download(&bases).await {
        if let Ok(text) = serde_json::to_string(&studio) {
            let _ = tokio::fs::write(&cache, text).await;
        }
        return Ok(Some(studio));
    }
    Ok(tokio::fs::read_to_string(&cache)
        .await
        .ok()
        .and_then(|t| serde_json::from_str::<Studio>(&t).ok())
        .and_then(Studio::sanitized))
}

/// Cambia de estudio. Un código vacío vuelve al predeterminado.
#[tauri::command]
pub async fn set_studio(
    app: tauri::AppHandle,
    base_dir: String,
    code: String,
) -> Result<(), String> {
    let base =
        crate::pathguard::ensure_within_str(&base_dir, &crate::pathguard::allowed_roots(&app))?;
    let mut config = read_config(&base).await;
    let code = code.trim();
    if code.is_empty() {
        config.as_object_mut().map(|c| c.remove("studio_url"));
    } else {
        let url = base_url_from_code(code).ok_or("Ese código no es válido.")?;
        if download(std::slice::from_ref(&url)).await.is_none() {
            return Err("No encontramos ningún estudio con ese código.".into());
        }
        config["studio_url"] = url.into();
    }
    tokio::fs::create_dir_all(&base)
        .await
        .map_err(|e| e.to_string())?;
    tokio::fs::write(base.join(CONFIG_FILE), config.to_string())
        .await
        .map_err(|e| e.to_string())?;
    for stale in [CACHE_FILE, "catalog_cache.json"] {
        let _ = tokio::fs::remove_file(base.join(stale)).await;
    }
    Ok(())
}
