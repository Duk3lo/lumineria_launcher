use lumineria_common::java::download::{self, JavaStatus};
use std::path::Path;

/// Versión mayor de Java recomendada para una versión de Minecraft.
#[tauri::command]
pub fn recommended_java(mc_version: String) -> u8 {
    lumineria_common::java::java_major_for(&mc_version)
}

#[tauri::command]
pub async fn verify_and_get_java(version: u8, base_dir: String) -> Result<String, String> {
    match download::check_local_java(version, Path::new(&base_dir)) {
        JavaStatus::Ready(path) => Ok(path.to_string_lossy().to_string()),
        JavaStatus::Missing => Err("Java no está instalado".to_string()),
    }
}

#[tauri::command]
pub async fn download_java_command(version: u8, base_dir: String) -> Result<String, String> {
    download::download_jre(
        crate::net::download_client(),
        version,
        Path::new(&base_dir),
        |_, _| {},
    )
    .await
    .map_err(|e| format!("{:?}", e))?;
    Ok("Java descargado y extraído".to_string())
}
