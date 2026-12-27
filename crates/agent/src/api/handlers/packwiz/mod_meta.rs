//! Imagen y página web de cada mod del pack.
//!
//! Se deducen del `.pw.toml` con `lumineria_common::modinfo`, que también usa el launcher.
//! Los datos de Modrinth se guardan en memoria para no repetir peticiones.

use crate::api::state::AppState;
use crate::system::packwiz;
use lumineria_common::modinfo::{fetch_modrinth_info, source_of, ModrinthInfo};
use protocol::ServerEvent;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use tokio::sync::mpsc;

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

/// Solo la página de una cuenta u organización de GitHub.
fn is_github_account(url: &str) -> bool {
    url.strip_prefix("https://github.com/").is_some_and(|name| {
        (1..=39).contains(&name.len())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    })
}

async fn write_website(
    root: &Path,
    id: &str,
    toml_path: &str,
    website: &str,
) -> Result<(), String> {
    if !is_github_account(website) || !toml_path.ends_with(".pw.toml") {
        return Err("Página o ficha de mod inválida.".into());
    }
    let scope = protocol::FileScope::Packwiz;
    let path = crate::api::utils::resolve_in_server(root, id, scope, toml_path)
        .await
        .map_err(|e| e.to_string())?;
    let text = tokio::fs::read_to_string(&path)
        .await
        .map_err(|e| e.to_string())?;
    let mut doc: toml::Table = text.parse().map_err(|_| "Ficha de mod dañada.")?;
    doc.insert("website".into(), website.into());
    let text = toml::to_string(&doc).map_err(|e| e.to_string())?;
    tokio::fs::write(&path, text)
        .await
        .map_err(|e| e.to_string())?;
    packwiz::refresh(&root.join(id).join("packwiz"))
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Cambia la página que se enseña al jugador para un mod del estudio.
pub(crate) async fn set_mod_website(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    toml_path: String,
    website: String,
) {
    let event = match write_website(&state.root, &id, &toml_path, &website).await {
        Ok(()) => ServerEvent::Ack {
            ok: true,
            message: None,
        },
        Err(message) => ServerEvent::Error { message },
    };
    let _ = tx.send(event);
}

#[cfg(test)]
#[test]
fn la_pagina_es_solo_una_cuenta_de_github() {
    assert!(is_github_account("https://github.com/KondraCreations"));
    for malo in [
        "https://github.com/",
        "https://github.com/a/b",
        "https://x.com/a",
        "http://github.com/a",
        "https://github.com/a?b",
    ] {
        assert!(!is_github_account(malo), "{malo}");
    }
}
