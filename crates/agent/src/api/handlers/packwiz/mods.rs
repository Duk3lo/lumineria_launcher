use super::init::{ensure_packwiz_initialized, refresh_or_warn};
use crate::api::state::AppState;
use crate::own_mods;
use crate::system::packwiz;
use protocol::ServerEvent;
use tokio::sync::mpsc;

pub(super) fn detect_add_source(query: &str) -> (&'static str, Option<String>) {
    let q = query.trim();
    if q.contains("curseforge.com") {
        return ("cf", None);
    }
    if q.contains("modrinth.com") || q.contains("cdn.modrinth.com") {
        return ("modrinth", None);
    }
    if q.starts_with("http://") || q.starts_with("https://") {
        // Link directo que no es de Modrinth/CurseForge -> packwiz url add
        let raw_name = q
            .split('/')
            .next_back()
            .unwrap_or("archivo")
            .split('?')
            .next()
            .unwrap_or("archivo")
            .trim_end_matches(".jar")
            .trim_end_matches(".zip")
            .to_string();
        let name = if raw_name.is_empty() {
            "archivo".to_string()
        } else {
            raw_name
        };
        return ("url", Some(name));
    }
    ("modrinth", None)
}

pub(super) fn resolve_meta_folder(category: &str) -> Option<String> {
    let c = category.trim();
    if c.is_empty() || c.eq_ignore_ascii_case("auto") {
        None
    } else if c.eq_ignore_ascii_case("root") || c.eq_ignore_ascii_case("raiz") || c == "." {
        Some(".".to_string())
    } else {
        Some(c.to_string())
    }
}

pub(crate) async fn add_mod(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    query: String,
    category: String,
) {
    let tx_clone = tx.clone();
    let root_clone = state.root.clone();
    tokio::spawn(async move {
        let dest_dir = root_clone.join(&id);
        let pack_dir = dest_dir.join("packwiz");
        let packwiz_bin = match packwiz::ensure().await {
            Ok(bin) => bin,
            Err(e) => {
                let _ = tx_clone.send(ServerEvent::Error {
                    message: e.to_string(),
                });
                return;
            }
        };

        if let Err(e) =
            ensure_packwiz_initialized(&dest_dir, &pack_dir, &packwiz_bin, &id, &tx_clone).await
        {
            let _ = tx_clone.send(ServerEvent::PackwizLog {
                id: id.clone(),
                line: format!("❌ {}", e),
            });
            return;
        }

        let (source, url_name) = detect_add_source(&query);
        let meta_folder = resolve_meta_folder(&category);

        let source_label = match source {
            "cf" => "CurseForge",
            "url" => "link directo",
            _ => "Modrinth",
        };
        let _ = tx_clone.send(ServerEvent::PackwizLog {
            id: id.clone(),
            line: format!("> Añadiendo '{}' ({})...", query, source_label),
        });

        let mut cmd = tokio::process::Command::new(&packwiz_bin);
        cmd.current_dir(&pack_dir);

        if source == "url" {
            cmd.arg("url").arg("add");
            cmd.arg(url_name.as_deref().unwrap_or("archivo"));
            cmd.arg(&query);
        } else {
            cmd.arg(source).arg("add").arg(&query);
        }
        cmd.arg("-y");
        if let Some(folder) = &meta_folder {
            cmd.arg("--meta-folder").arg(folder);
        }

        match cmd.output().await {
            Ok(out) => {
                let stdout = String::from_utf8_lossy(&out.stdout);
                let stderr = String::from_utf8_lossy(&out.stderr);
                if !stdout.is_empty() {
                    let _ = tx_clone.send(ServerEvent::PackwizLog {
                        id: id.clone(),
                        line: stdout.trim().to_string(),
                    });
                }
                if !stderr.is_empty() {
                    let _ = tx_clone.send(ServerEvent::PackwizLog {
                        id: id.clone(),
                        line: stderr.trim().to_string(),
                    });
                }
                if !out.status.success() {
                    let _ = tx_clone.send(ServerEvent::Error {
                        message: "No se pudo añadir el archivo. Revisá el log de arriba.".into(),
                    });
                    return;
                }
                let _ = tx_clone.send(ServerEvent::Ack {
                    ok: true,
                    message: None,
                });
            }
            Err(e) => {
                let _ = tx_clone.send(ServerEvent::PackwizLog {
                    id: id.clone(),
                    line: format!("❌ Error: {}", e),
                });
            }
        }
    });
}

/// Contenido de todos los `.pw.toml` del pack: `packwiz remove` los borra y
/// así se pueden guardar en la papelera los que desaparezcan.
async fn snapshot_pw_tomls(packwiz_dir: &std::path::Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut pending = vec![packwiz_dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(mut entries) = tokio::fs::read_dir(&dir).await else {
            continue;
        };
        while let Ok(Some(entry)) = entries.next_entry().await {
            let path = entry.path();
            let Ok(file_type) = entry.file_type().await else {
                continue;
            };
            if file_type.is_dir() {
                pending.push(path);
            } else if path.to_string_lossy().ends_with(".pw.toml") {
                if let Ok(bytes) = tokio::fs::read(&path).await {
                    found.push((path, bytes));
                }
            }
        }
    }
    found
}

/// Guarda en la papelera los `.pw.toml` que `snapshot` tenía y ya no existen.
async fn trash_removed_tomls(
    root: &std::path::Path,
    id: &str,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    snapshot: Vec<(std::path::PathBuf, Vec<u8>)>,
) {
    let trash = crate::trash::Trash::new(root);
    for (path, bytes) in snapshot {
        if path.exists() {
            continue;
        }
        match trash
            .put_bytes(&path, &bytes, protocol::TrashKind::Mod, Some(id))
            .await
        {
            Ok(item) => {
                let _ = tx.send(ServerEvent::Trashed { item });
            }
            Err(e) => tracing::warn!("no pude guardar {} en la papelera: {e}", path.display()),
        }
    }
}

pub(crate) async fn remove_mod(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    query: String,
) {
    let tx_clone = tx.clone();
    let root_clone = state.root.clone();
    tokio::spawn(async move {
        let dest_dir = root_clone.join(&id).join("packwiz");
        let packwiz_bin = match packwiz::ensure().await {
            Ok(bin) => bin,
            Err(e) => {
                let _ = tx_clone.send(ServerEvent::Error {
                    message: e.to_string(),
                });
                return;
            }
        };

        let _ = tx_clone.send(ServerEvent::PackwizLog {
            id: id.clone(),
            line: format!("> Quitando mod '{}'...", query),
        });
        let snapshot = snapshot_pw_tomls(&dest_dir).await;
        let output = tokio::process::Command::new(&packwiz_bin)
            .arg("remove")
            .arg(&query)
            .current_dir(&dest_dir)
            .output()
            .await;

        match output {
            Ok(out) => {
                let stdout = String::from_utf8_lossy(&out.stdout);
                let stderr = String::from_utf8_lossy(&out.stderr);
                if !stdout.is_empty() {
                    let _ = tx_clone.send(ServerEvent::PackwizLog {
                        id: id.clone(),
                        line: stdout.trim().to_string(),
                    });
                }
                if !stderr.is_empty() {
                    let _ = tx_clone.send(ServerEvent::PackwizLog {
                        id: id.clone(),
                        line: stderr.trim().to_string(),
                    });
                }
                trash_removed_tomls(&root_clone, &id, &tx_clone, snapshot).await;
                let _ = tx_clone.send(ServerEvent::Ack {
                    ok: true,
                    message: None,
                });
            }
            Err(e) => {
                let _ = tx_clone.send(ServerEvent::PackwizLog {
                    id: id.clone(),
                    line: format!("❌ Error: {}", e),
                });
            }
        }
    });
}

pub(crate) async fn upload_mod(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    filename: String,
    data_base64: String,
    folder: String,
    scope: protocol::FileScope,
) {
    let tx_clone = tx.clone();
    let root_clone = state.root.clone();
    let domain = state.domain.read().await.clone();
    tokio::spawn(async move {
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        let filename_lower = filename.to_lowercase();
        if filename.is_empty()
            || filename.contains('/')
            || filename.contains('\\')
            || filename.contains("..")
            || matches!(filename_lower.as_str(), "pack.toml" | "index.toml")
        {
            let _ = tx_clone.send(ServerEvent::PackwizLog {
                id: id.clone(),
                line: format!("❌ Nombre de archivo inválido o reservado: '{}'", filename),
            });
            return;
        }

        let base = crate::api::utils::base_dir_for_scope(&root_clone, &id, scope);
        let is_root = folder.is_empty() || folder == "." || folder == "root";
        let target_dir = if is_root {
            base.clone()
        } else {
            match crate::api::utils::resolve_in_server(&root_clone, &id, scope, &folder).await {
                Ok(p) => p,
                Err(e) => {
                    let _ = tx_clone.send(ServerEvent::PackwizLog {
                        id: id.clone(),
                        line: format!("❌ {}", e),
                    });
                    return;
                }
            }
        };
        let _ = tokio::fs::create_dir_all(&target_dir).await;

        let _ = tx_clone.send(ServerEvent::PackwizLog {
            id: id.clone(),
            line: format!("> Subiendo archivo '{}'...", filename),
        });

        match STANDARD.decode(&data_base64) {
            Ok(bytes) => {
                if scope == protocol::FileScope::Packwiz && filename_lower.ends_with(".jar") {
                    let dest_dir = root_clone.join(&id);
                    let ready = match packwiz::ensure().await {
                        Ok(bin) => ensure_packwiz_initialized(&dest_dir, &base, &bin, &id, &tx_clone)
                            .await
                            .map_err(|e| e.to_string()),
                        Err(e) => Err(e.to_string()),
                    };
                    if let Err(e) = ready {
                        let _ = tx_clone.send(ServerEvent::Error {
                            message: format!("❌ {e}"),
                        });
                        return;
                    }
                    upload_own_jar(
                        &base,
                        &target_dir,
                        &id,
                        &filename,
                        &bytes,
                        &domain,
                        &tx_clone,
                    )
                    .await;
                    return;
                }
                let file_path = target_dir.join(&filename);
                if let Err(e) = tokio::fs::write(&file_path, bytes).await {
                    let _ = tx_clone.send(ServerEvent::PackwizLog {
                        id: id.clone(),
                        line: format!("❌ Error guardando archivo: {}", e),
                    });
                    return;
                }

                if scope == protocol::FileScope::Packwiz {
                    refresh_or_warn(&base, &id, &tx_clone).await;

                    // === NUEVA AYUDITA DE AUTODETECCIÓN PARA SUBIDAS MANUALES ===
                    let folder_lower = folder.to_lowercase();
                    if folder_lower.contains("resourcepacks")
                        || folder_lower.contains("shaderpacks")
                    {
                        let relative_file_path = if is_root {
                            filename.clone()
                        } else {
                            format!("{}/{}", folder, filename)
                        };

                        let index_path = base.join("index.toml");
                        if let Ok(index_content) = tokio::fs::read_to_string(&index_path).await {
                            let mut new_content = String::new();
                            let mut in_target_file = false;
                            let mut added_meta = false;

                            for line in index_content.lines() {
                                if line.trim().starts_with("file =") {
                                    let f = line
                                        .split('=')
                                        .nth(1)
                                        .unwrap_or_default()
                                        .replace('"', "")
                                        .trim()
                                        .to_string();
                                    if f == relative_file_path {
                                        in_target_file = true;
                                        added_meta = false;
                                    } else {
                                        in_target_file = false;
                                    }
                                }

                                if in_target_file && line.trim().starts_with("[[files]]") {
                                    if !added_meta {
                                        new_content.push_str("meta.side = \"client\"\n");
                                    }
                                    in_target_file = false;
                                }

                                new_content.push_str(line);
                                new_content.push('\n');
                            }
                            if in_target_file && !added_meta {
                                new_content.push_str("meta.side = \"client\"\n");
                            }

                            let _ = tokio::fs::write(&index_path, new_content).await;

                            // Refrescar de nuevo para validar el index.toml limpio
                            refresh_or_warn(&base, &id, &tx_clone).await;
                        }
                    }
                }

                let _ = tx_clone.send(ServerEvent::PackwizLog {
                    id: id.clone(),
                    line: format!("✅ Archivo '{}' subido exitosamente.", filename),
                });
                let _ = tx_clone.send(ServerEvent::Ack {
                    ok: true,
                    message: None,
                });
            }
            Err(_) => {
                let _ = tx_clone.send(ServerEvent::PackwizLog {
                    id: id.clone(),
                    line: "❌ Error decodificando archivo Base64.".into(),
                });
            }
        }
    });
}

/// Sube un jar propio: se guarda en el pack con su `.pw.toml` para que se
/// descargue desde el pack publicado (ver `own_mods`).
pub(super) async fn upload_own_jar(
    pack_dir: &std::path::Path,
    target_dir: &std::path::Path,
    id: &str,
    filename: &str,
    bytes: &[u8],
    domain: &str,
    tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let log = |line: String| {
        let _ = tx.send(ServerEvent::PackwizLog {
            id: id.to_string(),
            line,
        });
    };
    let Ok(folder) = target_dir.strip_prefix(pack_dir) else {
        log(format!(
            "❌ La carpeta destino de '{filename}' está fuera del pack."
        ));
        return;
    };
    let folder = folder.to_string_lossy().replace('\\', "/");
    // URL provisional: la definitiva se fija al publicar, cuando se conoce
    // la carpeta destino del pack.
    let provisional = format!(
        "{domain}/{}",
        crate::docker::discovery::sanitize_container_name(id)
    );
    let meta = match own_mods::store_own_jar(pack_dir, &folder, filename, bytes, &provisional).await
    {
        Ok(meta) => meta,
        Err(e) => {
            log(format!(
                "❌ No pude guardar el mod propio '{filename}': {e:#}"
            ));
            return;
        }
    };
    log(format!(
        "📦 Mod propio guardado; metadatos en '{}'. Su URL se fija al publicar.",
        meta.strip_prefix(pack_dir).unwrap_or(&meta).display()
    ));

    match packwiz::refresh(pack_dir).await {
        Ok(_) => {
            log(format!("✅ Archivo '{filename}' subido exitosamente."));
            let _ = tx.send(ServerEvent::Ack {
                ok: true,
                message: None,
            });
        }
        Err(e) => log(format!("❌ {e}")),
    }
}
