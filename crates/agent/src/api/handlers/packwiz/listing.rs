use super::sides::apply_default_sides;
use crate::api::state::AppState;
use protocol::ServerEvent;
use tokio::sync::mpsc;

pub(super) fn category_for_path(rel_path: &str) -> String {
    match rel_path.split('/').next() {
        Some(first) if !first.is_empty() => first.to_string(),
        _ => "root".to_string(),
    }
}

fn collect_pack_files<'a>(
    pack_dir: &'a std::path::Path,
    rel: String,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Vec<String>> + Send + 'a>> {
    Box::pin(async move {
        let mut out = Vec::new();
        let target = if rel.is_empty() {
            pack_dir.to_path_buf()
        } else {
            pack_dir.join(&rel)
        };
        let Ok(mut entries) = tokio::fs::read_dir(&target).await else {
            return out;
        };
        while let Ok(Some(entry)) = entries.next_entry().await {
            let name = entry.file_name().to_string_lossy().to_string();
            if name == ".git" {
                continue;
            }
            let new_rel = if rel.is_empty() {
                name.clone()
            } else {
                format!("{}/{}", rel, name)
            };
            let is_dir = entry.file_type().await.map(|t| t.is_dir()).unwrap_or(false);
            if is_dir {
                out.extend(collect_pack_files(pack_dir, new_rel).await);
            } else {
                out.push(new_rel);
            }
        }
        out
    })
}

pub(super) async fn collect_mods_with_sides(
    packwiz_dir: &std::path::Path,
) -> Vec<protocol::PackwizMod> {
    let index_path = packwiz_dir.join("index.toml");

    let mut index_sides: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    if let Ok(index_content) = tokio::fs::read_to_string(&index_path).await {
        let mut current_file = String::new();
        for line in index_content.lines() {
            let line = line.trim();
            if line.starts_with("file =") {
                current_file = line
                    .split('=')
                    .nth(1)
                    .unwrap_or_default()
                    .replace('"', "")
                    .trim()
                    .to_string();
            }
            if line.starts_with("meta.side =") {
                let side = line
                    .split('=')
                    .nth(1)
                    .unwrap_or_default()
                    .replace('"', "")
                    .trim()
                    .to_string();
                if !current_file.is_empty() {
                    index_sides.insert(current_file.clone(), side);
                }
            }
        }
    }

    let all_files = collect_pack_files(packwiz_dir, String::new()).await;
    let mut files_list = Vec::new();
    let mut handled_meta_tomls: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    let mut referenced_targets: std::collections::HashSet<String> =
        std::collections::HashSet::new();

    for rel_path in &all_files {
        let lower = rel_path.to_lowercase();
        if lower == "pack.toml" || lower == "index.toml" {
            continue;
        }
        if std::path::Path::new(rel_path)
            .extension()
            .and_then(|e| e.to_str())
            != Some("toml")
        {
            continue;
        }

        let full_path = packwiz_dir.join(rel_path);
        let Ok(content) = tokio::fs::read_to_string(&full_path).await else {
            continue;
        };

        let mut mod_name = String::new();
        let mut mod_filename = String::new();
        let mut side = "both".to_string();
        for line in content.lines() {
            let line = line.trim();
            if line.starts_with("name =") {
                mod_name = line
                    .split('=')
                    .nth(1)
                    .unwrap_or_default()
                    .replace('"', "")
                    .trim()
                    .to_string();
            }
            if line.starts_with("filename =") {
                mod_filename = line
                    .split('=')
                    .nth(1)
                    .unwrap_or_default()
                    .replace('"', "")
                    .trim()
                    .to_string();
            }
            if line.starts_with("side =") {
                side = line
                    .split('=')
                    .nth(1)
                    .unwrap_or_default()
                    .replace('"', "")
                    .trim()
                    .to_string();
            }
        }
        if mod_name.is_empty() || mod_filename.is_empty() {
            continue;
        }

        let category = category_for_path(rel_path);
        let folder_prefix = match rel_path.rfind('/') {
            Some(idx) => &rel_path[..idx],
            None => "",
        };
        let final_filename = if folder_prefix.is_empty() {
            mod_filename.clone()
        } else {
            format!("{}/{}", folder_prefix, mod_filename)
        };

        handled_meta_tomls.insert(rel_path.clone());
        referenced_targets.insert(final_filename.clone());

        let meta = toml::from_str::<lumineria_common::packwiz::ModMeta>(&content).ok();
        let missing_file = match &meta {
            Some(meta) => crate::own_mods::missing_jar(packwiz_dir, rel_path, meta).await,
            None => false,
        };
        let download = meta.map(|meta| meta.download);
        let hash = download
            .as_ref()
            .filter(|d| matches!(d.hash_format.as_deref(), Some("sha1" | "sha256" | "sha512")))
            .and_then(|d| d.hash.clone());
        let github_release = download.and_then(|d| d.url).filter(|url| {
            url.starts_with("https://github.com/")
                && url.contains("/releases/download/")
                && !url.contains(['?', '#'])
        });
        files_list.push(protocol::PackwizMod {
            hash,
            github_release,
            missing_file,
            name: mod_name,
            filename: final_filename,
            toml_path: rel_path.clone(),
            side,
            category,
            ..Default::default()
        });
    }

    for rel_path in &all_files {
        let lower = rel_path.to_lowercase();
        if lower == "pack.toml" || lower == "index.toml" {
            continue;
        }
        if handled_meta_tomls.contains(rel_path) {
            continue;
        }
        if referenced_targets.contains(rel_path) || crate::own_mods::is_internal(rel_path) {
            continue;
        }

        let name = std::path::Path::new(rel_path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let side = index_sides
            .get(rel_path)
            .cloned()
            .unwrap_or_else(|| "both".to_string());
        let category = category_for_path(rel_path);

        files_list.push(protocol::PackwizMod {
            name,
            filename: rel_path.clone(),
            toml_path: rel_path.clone(),
            side,
            category,
            ..Default::default()
        });
    }

    apply_default_sides(packwiz_dir, &mut files_list).await;
    super::mod_meta::enrich(packwiz_dir, &mut files_list).await;

    files_list.sort_by(|a, b| {
        a.category
            .to_lowercase()
            .cmp(&b.category.to_lowercase())
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    files_list
}

pub(crate) async fn list_mods(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
) {
    let tx_clone = tx.clone();
    let root_clone = state.root.clone();
    tokio::spawn(async move {
        let packwiz_dir = root_clone.join(&id).join("packwiz");
        let files_list = collect_mods_with_sides(&packwiz_dir).await;
        let _ = tx_clone.send(ServerEvent::PackwizModsList {
            quota: crate::github::pack_quota(&packwiz_dir)
                .map_err(|e| tracing::warn!("No se pudo calcular la cuota: {e}"))
                .ok(),
            id,
            mods: files_list,
        });
    });
}

pub(crate) async fn remove_client_only_files(
    dest_dir: &std::path::Path,
    packwiz_dir: &std::path::Path,
    id: &str,
    tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let mods = collect_mods_with_sides(packwiz_dir).await;
    let mut removed = 0u32;

    for m in mods.iter().filter(|m| m.side == "client") {
        // `filename` sale de los .pw.toml: no se borra nada fuera del servidor.
        let Ok(target) = crate::api::utils::safe_join(dest_dir, &m.filename) else {
            continue;
        };
        if crate::api::utils::ensure_within(dest_dir, &target)
            .await
            .is_err()
        {
            continue;
        }
        if target.exists() {
            let res = if target.is_dir() {
                tokio::fs::remove_dir_all(&target).await
            } else {
                tokio::fs::remove_file(&target).await
            };
            if res.is_ok() {
                removed += 1;
            }
        }
    }

    if removed > 0 {
        let _ = tx.send(ServerEvent::PackwizLog {
            id: id.to_string(),
            line: format!(
                "🧹 Se quitaron {} archivo(s) marcados como 'Solo Cliente' que no debían estar en el servidor.",
                removed
            ),
        });
    }
}
