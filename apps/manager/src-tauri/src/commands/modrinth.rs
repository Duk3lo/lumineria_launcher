//! Buscador de mods de Modrinth para la pestaña «Descubrir» de un servidor.
//! Usa el mismo cliente que el launcher (`lumineria-common`); añadir el mod al pack
//! lo hace el agente con packwiz, que resuelve solo sus dependencias.

use crate::error::ManagerError;
use lumineria_common::modrinth::{self, SearchPage};

/// Mods más populares (o los que coincidan con `query`) para la versión y el loader del servidor.
#[tauri::command]
pub async fn modrinth_search(
    query: String,
    mc_version: String,
    loader_name: String,
    sort: String,
    offset: u32,
) -> Result<SearchPage, ManagerError> {
    let loader = modrinth::loader_slug(&loader_name).ok_or_else(|| {
        ManagerError::InvalidInput("Este tipo de servidor no usa mods de Modrinth.".into())
    })?;
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    let client = CLIENT.get_or_init(reqwest::Client::new);
    modrinth::search(client, &query, &mc_version, loader, &sort, offset, 24)
        .await
        .map_err(ManagerError::Network)
}
