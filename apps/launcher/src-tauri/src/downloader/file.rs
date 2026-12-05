use std::path::{Path, PathBuf};

use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::{net, pathguard};

/// Subdirectorio del directorio base donde se guardan los instaladores (.jar)
/// que el webview puede descargar y ejecutar.
pub const INSTALLERS_DIR: &str = "installers";

/// Valida que `path` sea un `.jar` dentro de `<base>/installers`.
pub fn ensure_installer_jar(app: &tauri::AppHandle, path: &str) -> Result<PathBuf, String> {
    let installers = pathguard::app_base_dir(app).join(INSTALLERS_DIR);
    let resolved = pathguard::ensure_within_str(path, &[installers])?;
    let is_jar = resolved
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("jar"));
    if !is_jar {
        return Err(format!(
            "Solo se permiten ficheros .jar: {}",
            resolved.display()
        ));
    }
    Ok(resolved)
}

#[tauri::command]
pub async fn download_generic_file(
    app: tauri::AppHandle,
    url: String,
    dest_path: String,
    sha256: Option<String>,
) -> Result<String, String> {
    let dest = ensure_installer_jar(&app, &dest_path)?;

    let parsed = reqwest::Url::parse(&url).map_err(|e| format!("URL no válida: {e}"))?;
    if !matches!(parsed.scheme(), "https" | "http") {
        return Err(format!("Esquema de URL no permitido: {}", parsed.scheme()));
    }

    let response = net::download_client()
        .get(parsed)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!("Error {} descargando", response.status()));
    }

    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| e.to_string())?;
    }
    let part = part_path(&dest);
    let result = write_stream(response, &part, sha256.as_deref()).await;
    if let Err(e) = result {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(e);
    }
    tokio::fs::rename(&part, &dest)
        .await
        .map_err(|e| e.to_string())?;
    Ok(dest_path)
}

fn part_path(dest: &Path) -> PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    dest.with_file_name(name)
}

async fn write_stream(
    response: reqwest::Response,
    part: &Path,
    expected_sha256: Option<&str>,
) -> Result<(), String> {
    let mut file = tokio::fs::File::create(part)
        .await
        .map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| e.to_string())?;
        hasher.update(&chunk);
        file.write_all(&chunk).await.map_err(|e| e.to_string())?;
    }
    file.flush().await.map_err(|e| e.to_string())?;

    if let Some(expected) = expected_sha256 {
        let computed = hex::encode(hasher.finalize());
        if !computed.eq_ignore_ascii_case(expected.trim()) {
            return Err(format!(
                "El sha256 no coincide (esperado {expected}, obtenido {computed})"
            ));
        }
    }
    Ok(())
}
