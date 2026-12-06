//! Imagen y página web de cada mod del pack.
//!
//! Se deducen del `.pw.toml` con `lumineria_common::modinfo`, que también usa el launcher.
//! Los datos de Modrinth se guardan en memoria para no repetir peticiones.

use lumineria_common::modinfo::{fetch_modrinth_info, source_of, ModrinthInfo};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

fn cache() -> &'static Mutex<HashMap<String, ModrinthInfo>> {
    static CACHE: OnceLock<Mutex<HashMap<String, ModrinthInfo>>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

/// Rellena `icon_url` y `website` de los mods que se puedan reconocer.
pub(super) async fn enrich(pack_dir: &Path, mods: &mut [protocol::PackwizMod]) {
    let mut sources = Vec::with_capacity(mods.len());
    for m in mods.iter() {
        let text = if m.toml_path.ends_with(".pw.toml") {
            tokio::fs::read_to_string(pack_dir.join(&m.toml_path))
                .await
                .unwrap_or_default()
        } else {
            String::new()
        };
        sources.push(source_of(&text));
    }

    let missing: Vec<String> = {
        let cache = cache().lock().unwrap_or_else(|e| e.into_inner());
        sources
            .iter()
            .filter_map(|s| s.modrinth_id.clone())
            .filter(|id| !cache.contains_key(id))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect()
    };
    let fetched = fetch_modrinth_info(crate::api::utils::http_client(), &missing).await;

    let mut cache = cache().lock().unwrap_or_else(|e| e.into_inner());
    cache.extend(fetched);
    for (m, source) in mods.iter_mut().zip(sources) {
        match source.modrinth_id.and_then(|id| cache.get(&id).cloned()) {
            Some(info) => {
                m.icon_url = info.icon_url;
                m.website = Some(info.website);
            }
            None => m.website = source.website,
        }
    }
}
