//! Mods que el jugador añade desde Modrinth a SUS instancias.
//!
//! Las instancias publicadas (`is_official`) las gestiona el pack del estudio y no admiten
//! mods extra. Aquí cada descarga sale solo del CDN de Modrinth, se comprueba su `sha1`
//! y queda anotada en `lumineria_user_mods.json` para poder listarla y quitarla sin tocar
//! los mods del pack.

use crate::error::LauncherError;
use crate::{net, pathguard};
use lumineria_common::modrinth::{self, SearchPage};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const MANIFEST: &str = "lumineria_user_mods.json";
/// Cuántos niveles de dependencias se siguen (un mod que pide otro que pide otro…).
const MAX_DEPENDENCY_DEPTH: usize = 3;
const MAX_MODS_PER_INSTALL: usize = 12;
pub(super) const MAX_JAR_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserMod {
    pub project_id: String,
    pub title: String,
    pub icon_url: Option<String>,
    pub filename: String,
    pub version: String,
    /// `true` si se instaló solo porque otro mod lo necesitaba.
    #[serde(default)]
    pub is_dependency: bool,
}

pub(super) fn validation(message: impl Into<String>) -> LauncherError {
    LauncherError::Validation(message.into())
}

fn manifest_path(instance_dir: &Path) -> PathBuf {
    instance_dir.join(MANIFEST)
}

pub(super) fn read_manifest(instance_dir: &Path) -> Vec<UserMod> {
    std::fs::read_to_string(manifest_path(instance_dir))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub(super) fn write_manifest(instance_dir: &Path, mods: &[UserMod]) -> Result<(), LauncherError> {
    std::fs::write(
        manifest_path(instance_dir),
        serde_json::to_string_pretty(mods)?,
    )?;
    Ok(())
}

/// ¿El perfil es una instancia publicada por el estudio? Si no existe, se trata como propia.
pub(super) fn is_official_profile(app: &tauri::AppHandle, profile_id: &str) -> bool {
    let path = pathguard::app_base_dir(app).join("profiles.json");
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .map(|profiles| profiles[profile_id]["is_official"].as_bool() == Some(true))
        .unwrap_or(false)
}

pub(super) fn checked_instance_dir(
    app: &tauri::AppHandle,
    instance_dir: &str,
) -> Result<PathBuf, LauncherError> {
    pathguard::ensure_within_str(instance_dir, &pathguard::allowed_roots(app)).map_err(validation)
}

#[tauri::command]
pub async fn modrinth_search(
    query: String,
    mc_version: String,
    loader_name: String,
    sort: String,
    offset: u32,
) -> Result<SearchPage, LauncherError> {
    let loader = modrinth::loader_slug(&loader_name)
        .ok_or_else(|| validation("Esta instancia no admite mods (es Vanilla)."))?;
    modrinth::search(
        net::http_client(),
        &query,
        &mc_version,
        loader,
        &sort,
        offset,
        24,
    )
    .await
    .map_err(LauncherError::Network)
}

#[tauri::command(async)]
pub fn list_user_mods(
    app: tauri::AppHandle,
    instance_dir: String,
) -> Result<Vec<UserMod>, LauncherError> {
    let dir = checked_instance_dir(&app, &instance_dir)?;
    Ok(read_manifest(&dir))
}

pub(super) async fn download_verified(url: &str, sha1: &str) -> Result<Vec<u8>, LauncherError> {
    if !modrinth::is_trusted_download(url) {
        return Err(validation("La descarga no viene del CDN de Modrinth."));
    }
    let response = net::download_client()
        .get(url)
        .send()
        .await
        .map_err(|e| LauncherError::Network(format!("No se pudo descargar el mod: {e}")))?
        .error_for_status()
        .map_err(|e| LauncherError::Network(format!("Modrinth respondió con error: {e}")))?;
    if response.content_length().unwrap_or(0) > MAX_JAR_BYTES {
        return Err(validation("El mod pesa demasiado."));
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|e| LauncherError::Network(e.to_string()))?;
    if bytes.len() as u64 > MAX_JAR_BYTES {
        return Err(validation("El mod pesa demasiado."));
    }
    crate::hashutil::verify_bytes(&bytes, sha1, "sha1")
        .map_err(|_| validation("El archivo descargado no coincide con su firma (sha1)."))?;
    Ok(bytes.to_vec())
}

/// Instala un mod de Modrinth y las dependencias obligatorias que falten.
/// Devuelve la lista completa de mods propios de la instancia.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn install_user_mod(
    app: tauri::AppHandle,
    profile_id: String,
    instance_dir: String,
    mc_version: String,
    loader_name: String,
    project_id: String,
    title: String,
    icon_url: Option<String>,
) -> Result<Vec<UserMod>, LauncherError> {
    pathguard::validate_id(&profile_id).map_err(validation)?;
    pathguard::validate_id(&project_id).map_err(validation)?;
    if is_official_profile(&app, &profile_id) {
        return Err(validation(
            "Las instancias publicadas no admiten mods extra: usa una instancia propia.",
        ));
    }
    let loader = modrinth::loader_slug(&loader_name)
        .ok_or_else(|| validation("Esta instancia no admite mods (es Vanilla)."))?;
    let dir = checked_instance_dir(&app, &instance_dir)?;
    let mods_dir = dir.join("mods");
    tokio::fs::create_dir_all(&mods_dir).await?;

    let mut installed = read_manifest(&dir);
    let mut seen: HashSet<String> = installed.iter().map(|m| m.project_id.clone()).collect();
    // (proyecto, título, icono, ¿es dependencia?, profundidad)
    let mut queue = vec![(project_id.clone(), title, icon_url, false, 0usize)];
    let mut added = 0usize;

    while let Some((project, name, icon, is_dependency, depth)) = queue.pop() {
        if !seen.insert(project.clone()) && is_dependency {
            continue;
        }
        if installed.iter().any(|m| m.project_id == project) && !is_dependency {
            continue; // ya instalado: nada que hacer
        }
        if added >= MAX_MODS_PER_INSTALL {
            return Err(validation(
                "Demasiadas dependencias; instala los mods de uno en uno.",
            ));
        }
        let Some(version) =
            modrinth::resolve_latest(net::http_client(), &project, &mc_version, loader)
                .await
                .map_err(LauncherError::Network)?
        else {
            if is_dependency {
                continue; // una dependencia sin versión compatible no bloquea el mod principal
            }
            return Err(validation(format!(
                "«{name}» no tiene una versión para Minecraft {mc_version} con {loader_name}."
            )));
        };
        let filename = modrinth::safe_filename(&version.file.filename)
            .ok_or_else(|| validation("El nombre del archivo del mod no es válido."))?;
        let bytes = download_verified(&version.file.url, &version.file.sha1).await?;
        tokio::fs::write(mods_dir.join(&filename), &bytes).await?;
        added += 1;

        installed.retain(|m| m.project_id != project);
        installed.push(UserMod {
            project_id: project.clone(),
            title: name,
            icon_url: icon,
            filename,
            version: version.version_number,
            is_dependency,
        });
        write_manifest(&dir, &installed)?;

        if depth < MAX_DEPENDENCY_DEPTH {
            for dep in version.required_projects {
                if !seen.contains(&dep) {
                    queue.push((dep.clone(), dep, None, true, depth + 1));
                }
            }
        }
    }
    Ok(installed)
}

/// Quita un mod propio y, de paso, las dependencias que nadie más usaba no se tocan:
/// el jugador las ve en su lista y decide.
#[tauri::command(async)]
pub fn remove_user_mod(
    app: tauri::AppHandle,
    instance_dir: String,
    project_id: String,
) -> Result<Vec<UserMod>, LauncherError> {
    let dir = checked_instance_dir(&app, &instance_dir)?;
    let mut installed = read_manifest(&dir);
    if let Some(found) = installed.iter().find(|m| m.project_id == project_id) {
        let jar = dir.join("mods").join(&found.filename);
        // Nombre del manifiesto ya validado al instalar; se vuelve a comprobar por si se editó a mano.
        if modrinth::safe_filename(&found.filename).is_some() {
            let _ = std::fs::remove_file(&jar);
            let _ = std::fs::remove_file(jar.with_extension("jar.disabled"));
        }
    }
    installed.retain(|m| m.project_id != project_id);
    write_manifest(&dir, &installed)?;
    Ok(installed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_manifiesto_se_guarda_y_se_lee() {
        let dir = std::env::temp_dir().join(format!("lum-um-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mods = vec![UserMod {
            project_id: "P7dR8mSH".into(),
            title: "Fabric API".into(),
            icon_url: None,
            filename: "fabric-api.jar".into(),
            version: "0.116".into(),
            is_dependency: false,
        }];
        write_manifest(&dir, &mods).unwrap();
        assert_eq!(read_manifest(&dir), mods);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sin_manifiesto_no_hay_mods() {
        assert!(read_manifest(Path::new("/no/existe/lumineria")).is_empty());
    }
}
