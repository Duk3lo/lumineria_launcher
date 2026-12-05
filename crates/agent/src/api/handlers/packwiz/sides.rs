use super::init::refresh_or_warn;
use crate::api::state::AppState;
use crate::system::packwiz;
use protocol::ServerEvent;
use tokio::sync::mpsc;

pub(super) fn suggest_default_side(rel_path: &str) -> Option<&'static str> {
    let lower = rel_path.to_lowercase();
    let file_name = lower.rsplit('/').next().unwrap_or(&lower);
    let top_folder = lower.split('/').next().unwrap_or("");

    // Carpetas completas con lado obvio
    if top_folder == "plugins" {
        return Some("server");
    }
    if top_folder == "resourcepacks" || top_folder == "shaderpacks" {
        return Some("client");
    }

    // Archivos puntuales conocidos (normalmente en la raíz del pack)
    match file_name {
        "options.txt"
        | "optionsof.txt"
        | "optionsshaders.txt"
        | "servers.dat"
        | "hotbar.nbt"
        | "usercache.json"
        | "realms_persistence.json" => Some("client"),
        "ops.json"
        | "whitelist.json"
        | "banned-players.json"
        | "banned-ips.json"
        | "bukkit.yml"
        | "spigot.yml"
        | "paper.yml"
        | "paper-global.yml"
        | "paper-world-defaults.yml"
        | "commands.yml"
        | "permissions.yml"
        | "help.yml"
        | "server.properties" => Some("server"),
        _ => None, // "config/" queda ambiguo a propósito: elegís vos por archivo
    }
}

pub(super) async fn apply_default_sides(
    packwiz_dir: &std::path::Path,
    files_list: &mut [protocol::PackwizMod],
) {
    let mut any_changed = false;

    for m in files_list.iter_mut() {
        if m.side != "both" {
            continue;
        }
        let Some(suggested) = suggest_default_side(&m.filename) else {
            continue;
        };

        let full_path = packwiz_dir.join(&m.toml_path);
        let is_meta_toml = m.toml_path.ends_with(".toml") && {
            if let Ok(content) = tokio::fs::read_to_string(&full_path).await {
                let has_name = content.lines().any(|l| l.trim().starts_with("name ="));
                let has_filename = content.lines().any(|l| l.trim().starts_with("filename ="));
                has_name && has_filename
            } else {
                false
            }
        };

        if is_meta_toml {
            if let Ok(content) = tokio::fs::read_to_string(&full_path).await {
                let mut found = false;
                let new_lines: Vec<String> = content
                    .lines()
                    .map(|line| {
                        if line.trim_start().starts_with("side =") {
                            found = true;
                            format!("side = \"{}\"", suggested)
                        } else {
                            line.to_string()
                        }
                    })
                    .collect();
                let mut new_content = new_lines.join("\n");
                if !found {
                    new_content.push_str(&format!("\nside = \"{}\"", suggested));
                }
                new_content.push('\n');
                if tokio::fs::write(&full_path, new_content).await.is_ok() {
                    m.side = suggested.to_string();
                    any_changed = true;
                }
            }
        } else {
            let index_path = packwiz_dir.join("index.toml");
            if let Ok(content) = tokio::fs::read_to_string(&index_path).await {
                let mut new_content = String::new();
                let mut in_target_file = false;
                let mut added_meta = false;

                for line in content.lines() {
                    if line.trim().starts_with("file =") {
                        let f = line
                            .split('=')
                            .nth(1)
                            .unwrap_or_default()
                            .replace('"', "")
                            .trim()
                            .to_string();
                        in_target_file = f == m.toml_path;
                        added_meta = false;
                    }

                    if in_target_file && line.trim().starts_with("[[files]]") {
                        new_content.push_str(&format!("meta.side = \"{}\"\n", suggested));
                        added_meta = true;
                        in_target_file = false;
                    }

                    new_content.push_str(line);
                    new_content.push('\n');
                }
                if in_target_file && !added_meta {
                    new_content.push_str(&format!("meta.side = \"{}\"\n", suggested));
                }

                if tokio::fs::write(&index_path, new_content).await.is_ok() {
                    m.side = suggested.to_string();
                    any_changed = true;
                }
            }
        }
    }

    if any_changed {
        // Es el listado de mods: no hay a quién devolver el error.
        if let Err(e) = packwiz::refresh(packwiz_dir).await {
            tracing::warn!("no pude reindexar {}: {e}", packwiz_dir.display());
        }
    }
}

pub(crate) async fn change_mod_side(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    toml_path: String,
    side: String,
) {
    let tx_clone = tx.clone();
    let root_clone = state.root.clone();
    tokio::spawn(async move {
        if !matches!(side.as_str(), "client" | "server" | "both") {
            let _ = tx_clone.send(ServerEvent::Error {
                message: format!("Lado inválido: '{side}' (usa client, server o both)."),
            });
            return;
        }
        let packwiz_dir = root_clone.join(&id).join("packwiz");

        let full_path = match crate::api::utils::resolve_in_server(
            &root_clone,
            &id,
            protocol::FileScope::Packwiz,
            &toml_path,
        )
        .await
        {
            Ok(p) => p,
            Err(e) => {
                let _ = tx_clone.send(ServerEvent::Error {
                    message: e.to_string(),
                });
                return;
            }
        };

        let is_meta_toml = toml_path.ends_with(".toml") && {
            if let Ok(content) = tokio::fs::read_to_string(&full_path).await {
                let has_name = content.lines().any(|l| l.trim().starts_with("name ="));
                let has_filename = content.lines().any(|l| l.trim().starts_with("filename ="));
                has_name && has_filename
            } else {
                false
            }
        };

        if is_meta_toml {
            if let Ok(content) = tokio::fs::read_to_string(&full_path).await {
                let mut found = false;
                let new_lines: Vec<String> = content
                    .lines()
                    .map(|line| {
                        if line.trim_start().starts_with("side =") {
                            found = true;
                            format!("side = \"{}\"", side)
                        } else {
                            line.to_string()
                        }
                    })
                    .collect();

                let mut new_content = new_lines.join("\n");
                if !found {
                    new_content.push_str(&format!("\nside = \"{}\"", side));
                }
                new_content.push('\n');
                let _ = tokio::fs::write(&full_path, new_content).await;
            }
        } else {
            let index_path = packwiz_dir.join("index.toml");
            if let Ok(content) = tokio::fs::read_to_string(&index_path).await {
                let mut new_content = String::new();
                let mut in_target_file = false;
                let mut added_meta = false;

                for line in content.lines() {
                    if line.trim().starts_with("file =") {
                        let f = line
                            .split('=')
                            .nth(1)
                            .unwrap_or_default()
                            .replace('"', "")
                            .trim()
                            .to_string();
                        in_target_file = f == toml_path;
                        added_meta = false;
                    }

                    if in_target_file && line.trim().starts_with("meta.side =") {
                        if side == "both" {
                            continue;
                        } else {
                            new_content.push_str(&format!("meta.side = \"{}\"\n", side));
                            added_meta = true;
                            continue;
                        }
                    }

                    if in_target_file && line.trim().starts_with("[[files]]") {
                        if !added_meta && side != "both" {
                            new_content.push_str(&format!("meta.side = \"{}\"\n", side));
                        }
                        in_target_file = false;
                    }

                    new_content.push_str(line);
                    new_content.push('\n');
                }
                if in_target_file && !added_meta && side != "both" {
                    new_content.push_str(&format!("meta.side = \"{}\"\n", side));
                }

                let _ = tokio::fs::write(&index_path, new_content).await;
            }
        }

        refresh_or_warn(&packwiz_dir, &id, &tx_clone).await;

        let _ = tx_clone.send(ServerEvent::PackwizLog {
            id: id.clone(),
            line: format!("✅ Lado cambiado a '{}' para {}.", side, toml_path),
        });

        let _ = tx_clone.send(ServerEvent::Ack {
            ok: true,
            message: None,
        });
    });
}
