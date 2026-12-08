//! Buscador de Modrinth para la pestaña «Descubrir» de un servidor.
//! Usa el mismo cliente que el launcher (`lumineria-common`); añadir el mod al pack
//! lo hace el agente (packwiz, lista de plugins o carpeta de datapacks).

use crate::error::ManagerError;
use lumineria_common::modrinth::{self, SearchPage};

fn client() -> &'static reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT.get_or_init(reqwest::Client::new)
}

/// Contenido popular (o que coincida con `query`) del tipo `kind`, filtrado para el servidor.
#[tauri::command]
pub async fn modrinth_search(
    query: String,
    kind: String,
    mc_version: String,
    loader_name: String,
    sort: String,
    offset: u32,
) -> Result<SearchPage, ManagerError> {
    let facets = modrinth::content_facets(&kind, &loader_name, &mc_version).ok_or_else(|| {
        ManagerError::InvalidInput("Este tipo de servidor no admite ese contenido.".into())
    })?;
    modrinth::run_search(client(), &query, &facets, &sort, offset, 24)
        .await
        .map_err(ManagerError::Network)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModpackChoice {
    version_id: String,
    version_number: String,
}

/// Última versión estable del modpack para el Minecraft y loader del servidor, o un error claro.
#[tauri::command]
pub async fn modrinth_check_modpack(
    project_id: String,
    mc_version: String,
    loader_name: String,
) -> Result<ModpackChoice, ManagerError> {
    let loader = modrinth::loader_slug(&loader_name)
        .filter(|_| lumineria_common::mrpack::is_valid_modrinth_id(&project_id))
        .ok_or_else(|| ManagerError::InvalidInput("Modpack o servidor no válido.".into()))?;
    modrinth::resolve_modpack(client(), &project_id, Some((&mc_version, loader)))
        .await
        .map_err(ManagerError::Network)?
        .map(|f| ModpackChoice {
            version_id: f.version_id,
            version_number: f.version_number,
        })
        .ok_or_else(|| {
            ManagerError::InvalidInput(format!(
                "Este modpack no tiene versión estable para Minecraft {mc_version} con {loader}."
            ))
        })
}
