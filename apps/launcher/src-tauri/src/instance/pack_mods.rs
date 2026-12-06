//! Mods de un pack publicado, con su imagen y su web, para mostrarlos antes de instalar.

use lumineria_common::modinfo::{self, PackMod};

/// Lee el pack del catálogo (`packwiz_url`) y devuelve sus mods. Si no se puede leer,
/// devuelve una lista vacía: la interfaz simplemente no muestra la sección.
#[tauri::command]
pub async fn fetch_pack_mods(pack_url: String) -> Vec<PackMod> {
    let mut out = Vec::new();
    for candidate in crate::net::pack_url_candidates(&pack_url, crate::net::modpacks_api_urls()) {
        out = modinfo::fetch_pack_mods(crate::net::http_client(), &candidate).await;
        if !out.is_empty() {
            break;
        }
    }
    out
}

/// Texto de un archivo suelto del pack (configuración…) para la vista previa. Prueba los espejos.
#[tauri::command]
pub async fn fetch_pack_file_text(pack_url: String, path: String) -> Option<String> {
    for candidate in crate::net::pack_url_candidates(&pack_url, crate::net::modpacks_api_urls()) {
        if let Some(text) =
            modinfo::fetch_pack_file_text(crate::net::http_client(), &candidate, &path).await
        {
            return Some(text);
        }
    }
    None
}
