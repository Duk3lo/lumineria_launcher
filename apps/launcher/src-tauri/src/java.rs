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

pub(crate) fn manifest_java(manifest: &serde_json::Value, mc: &str) -> Result<u8, String> {
    match manifest.pointer("/javaVersion/majorVersion") {
        Some(major) => major
            .as_u64()
            .filter(|n| (8..=255).contains(n))
            .map(|n| n as u8)
            .ok_or_else(|| "Versión de Java inválida en el manifiesto.".into()),
        None => Ok(lumineria_common::java::java_major_for(mc)),
    }
}

#[tauri::command]
pub async fn installed_java_major(
    app: tauri::AppHandle,
    instance_dir: String,
    version_id: String,
    mc_version: String,
) -> Result<u8, String> {
    let dir =
        crate::pathguard::ensure_within_str(&instance_dir, &crate::pathguard::allowed_roots(&app))?;
    crate::pathguard::validate_id(&version_id)?;
    crate::pathguard::validate_id(&mc_version)?;
    let id = if dir
        .join("versions")
        .join(&version_id)
        .join(format!("{version_id}.json"))
        .try_exists()
        .map_err(|e| e.to_string())?
    {
        &version_id
    } else {
        &mc_version
    };
    let resolved = crate::games::minecraft::version::load_merged_version(&dir, id).await?;
    manifest_java(&resolved, &mc_version)
}
