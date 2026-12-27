use super::init::{ensure_packwiz_initialized, ensure_packwiz_ready, refresh_or_warn};
use super::jar_links::{self, JarFile, LinkOutcome};
use crate::api::state::AppState;
use crate::jar_check::{self, JarCheckError};
use crate::own_mods;
use crate::system::packwiz;
use crate::validation;
use percent_encoding::percent_decode_str;
use protocol::ServerEvent;
use std::path::Path;
use tokio::sync::mpsc;

/// De dónde viene lo que se quiere añadir al pack.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum AddSource {
    CurseForge,
    Modrinth,
    /// Raíz de un repositorio de GitHub: `packwiz github add`.
    GitHub,
    /// Enlace directo a un `.jar`; `name` es el nombre seguro del mod.
    DirectJar {
        name: String,
    },
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub(super) enum AddSourceError {
    #[error(
        "Solo se admite la raíz de un repositorio de GitHub (github.com/dueño/repo) o un .jar de sus releases."
    )]
    GitHubNotRepo,
    #[error(
        "El enlace directo debe apuntar a un archivo .jar: una página web no se puede añadir como mod."
    )]
    NotJar,
}

pub(super) fn detect_add_source(query: &str) -> Result<AddSource, AddSourceError> {
    let q = query.trim();
    if q.contains("curseforge.com") {
        return Ok(AddSource::CurseForge);
    }
    if q.contains("modrinth.com") || q.contains("cdn.modrinth.com") {
        return Ok(AddSource::Modrinth);
    }
    if !(q.starts_with("http://") || q.starts_with("https://")) {
        return Ok(AddSource::Modrinth);
    }

    let without_query = q.split(['?', '#']).next().unwrap_or(q);
    let last_segment = without_query.rsplit('/').next().unwrap_or_default();
    let file = percent_decode_str(last_segment).decode_utf8_lossy();
    if let Some(stem) = jar_stem(&file) {
        return Ok(AddSource::DirectJar {
            name: safe_name(stem),
        });
    }
    if is_github_repo(without_query) {
        return Ok(AddSource::GitHub);
    }
    if split_http_url(without_query).is_some_and(|(host, _)| host == "github.com") {
        return Err(AddSourceError::GitHubNotRepo);
    }
    Err(AddSourceError::NotJar)
}

/// Separa `https://host/ruta` en host (en minúsculas, sin `www.`) y ruta.
fn split_http_url(url: &str) -> Option<(String, &str)> {
    let rest = url.split_once("://")?.1;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_ascii_lowercase();
    Some((host.strip_prefix("www.").unwrap_or(&host).to_string(), path))
}

/// `github.com/dueño/repo`, con o sin `.git` o `/` final: la raíz de un repo.
fn is_github_repo(url: &str) -> bool {
    split_http_url(url).is_some_and(|(host, path)| {
        host == "github.com" && path.split('/').filter(|s| !s.is_empty()).count() == 2
    })
}

/// Nombre del archivo sin la extensión `.jar` (sin distinguir mayúsculas).
fn jar_stem(file: &str) -> Option<&str> {
    let stem_len = file.len().checked_sub(".jar".len())?;
    file.get(stem_len..)?
        .eq_ignore_ascii_case(".jar")
        .then(|| &file[..stem_len])
}

/// Nombre seguro para el mod: solo letras, números y `-_.+`, sin `..` ni
/// puntos al principio o al final, así que nunca forma una ruta.
fn safe_name(raw: &str) -> String {
    let mut name: String = raw
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '+') {
                c
            } else {
                '_'
            }
        })
        .collect();
    while name.contains("..") {
        name = name.replace("..", ".");
    }
    let name = name.trim_matches('.');
    if name.is_empty() {
        "archivo".to_string()
    } else {
        name.to_string()
    }
}

/// Descarga el `.jar` de un enlace directo para comprobarlo antes de añadirlo.
async fn fetch_jar(url: &str) -> anyhow::Result<Vec<u8>> {
    const MAX_JAR_BYTES: usize = 512 * 1024 * 1024;
    let response = crate::api::utils::http_client()
        .get(url)
        .send()
        .await?
        .error_for_status()?;
    let bytes = response.bytes().await?;
    anyhow::ensure!(
        bytes.len() <= MAX_JAR_BYTES,
        "el archivo pesa más de 512 MB"
    );
    Ok(bytes.to_vec())
}

/// Un `.jar` del pack tiene que ser un mod del loader del servidor.
async fn check_jar_for_pack(
    dest_dir: &Path,
    file: &str,
    bytes: &[u8],
) -> Result<(), JarCheckError> {
    let pack = jar_check::pack_loader(dest_dir).await;
    jar_check::check_mod_jar(file, bytes, pack)
}

const BLOCKED_HINT: &str = "⛔ El autor de este mod no permite que otros lo distribuyan (CurseForge lo excluye de su API). Opciones: descárgalo tú desde su página y súbelo con «Subir custom» si su licencia lo permite, busca el mismo mod en Modrinth, o pídele permiso al autor.";

/// ¿La salida de packwiz indica que el autor bloqueó la descarga por terceros?
pub(super) fn is_blocked_by_author(output: &str) -> bool {
    let text = output.to_lowercase();
    text.contains("downloaded manually")
        || text.contains("excluded from the curseforge api")
        || text.contains("not allow")
}

/// Comprueba un enlace directo a `.jar` descargándolo antes de añadirlo.
/// Devuelve los bytes para poder leer después sus dependencias.
async fn check_direct_jar(url: &str, name: &str, dest_dir: &Path) -> Result<Vec<u8>, String> {
    let bytes = fetch_jar(url)
        .await
        .map_err(|e| format!("No pude descargar '{name}' para comprobarlo: {e:#}"))?;
    check_jar_for_pack(dest_dir, name, &bytes)
        .await
        .map_err(|e| e.to_string())?;
    Ok(bytes)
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
        let source = match detect_add_source(&query) {
            Ok(source) => source,
            Err(e) => {
                let _ = tx_clone.send(ServerEvent::Error {
                    message: e.to_string(),
                });
                return;
            }
        };
        let dest_dir = root_clone.join(&id);
        let pack_dir = dest_dir.join("packwiz");
        let Some(packwiz_bin) = ensure_packwiz_ready(&dest_dir, &pack_dir, &id, &tx_clone).await
        else {
            return;
        };

        let meta_folder = resolve_meta_folder(&category);

        let source_label = match &source {
            AddSource::CurseForge => "CurseForge",
            AddSource::Modrinth => "Modrinth",
            AddSource::GitHub => "GitHub",
            AddSource::DirectJar { .. } => "link directo",
        };
        let _ = tx_clone.send(ServerEvent::PackwizLog {
            id: id.clone(),
            line: format!("> Añadiendo '{}' ({})...", query, source_label),
        });

        let mut cmd = tokio::process::Command::new(&packwiz_bin);
        cmd.current_dir(&pack_dir);
        let mut direct_bytes: Option<Vec<u8>> = None;

        match &source {
            AddSource::CurseForge => {
                cmd.args(["cf", "add"]).arg(&query);
            }
            AddSource::Modrinth => {
                cmd.args(["modrinth", "add"]).arg(&query);
            }
            AddSource::GitHub => {
                cmd.args(["github", "add"]).arg(&query);
            }
            AddSource::DirectJar { name } => {
                match check_direct_jar(&query, name, &dest_dir).await {
                    Ok(bytes) => direct_bytes = Some(bytes),
                    Err(message) => {
                        let _ = tx_clone.send(ServerEvent::Error { message });
                        return;
                    }
                }
                cmd.args(["url", "add"]).arg(name).arg(&query);
            }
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
                    if is_blocked_by_author(&format!("{stdout}{stderr}")) {
                        let _ = tx_clone.send(ServerEvent::PackwizLog {
                            id: id.clone(),
                            line: BLOCKED_HINT.into(),
                        });
                    }
                    let _ = tx_clone.send(ServerEvent::Error {
                        message: "No se pudo añadir el archivo. Revisá el log de arriba.".into(),
                    });
                    return;
                }
                if let Some(bytes) = &direct_bytes {
                    install_jar_dependencies(&packwiz_bin, &pack_dir, &id, bytes, &tx_clone).await;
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
pub(super) async fn snapshot_pw_tomls(
    packwiz_dir: &std::path::Path,
) -> Vec<(std::path::PathBuf, Vec<u8>)> {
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
                    if let Err(e) = validation::validate_jar_filename(&filename) {
                        let _ = tx_clone.send(ServerEvent::Error {
                            message: e.to_string(),
                        });
                        return;
                    }
                    let dest_dir = root_clone.join(&id);
                    let target = JarTarget {
                        id: &id,
                        server_dir: &dest_dir,
                        pack_dir: &base,
                        target_dir: &target_dir,
                    };
                    add_jar_to_pack(&target, &filename, &bytes, &domain, &tx_clone).await;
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

/// Carpetas donde cae un `.jar` subido: el servidor, el pack y la carpeta destino.
pub(super) struct JarTarget<'a> {
    pub id: &'a str,
    pub server_dir: &'a Path,
    pub pack_dir: &'a Path,
    pub target_dir: &'a Path,
}

/// Serializa las subidas de jars: cada una toca el índice del pack.
pub(super) static JAR_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Añade un `.jar` al pack por enlace de Modrinth o CurseForge si se puede
/// verificar; si no, lo sube como mod propio. Deja un resultado por archivo.
async fn add_jar_to_pack(
    target: &JarTarget<'_>,
    filename: &str,
    bytes: &[u8],
    domain: &str,
    tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let log = |line: String| {
        let _ = tx.send(ServerEvent::PackwizLog {
            id: target.id.to_string(),
            line,
        });
    };
    if let Err(e) = check_jar_for_pack(target.server_dir, filename, bytes).await {
        let _ = tx.send(ServerEvent::Error {
            message: e.to_string(),
        });
        return;
    }
    let ready = match packwiz::ensure().await {
        Ok(bin) => {
            ensure_packwiz_initialized(target.server_dir, target.pack_dir, &bin, target.id, tx)
                .await
                .map(|()| bin)
                .map_err(|e| e.to_string())
        }
        Err(e) => Err(e.to_string()),
    };
    let bin = match ready {
        Ok(bin) => bin,
        Err(e) => {
            let _ = tx.send(ServerEvent::Error {
                message: format!("❌ {e}"),
            });
            return;
        }
    };

    let _guard = JAR_LOCK.lock().await;
    if let Some(meta) = jar_links::find_duplicate(target.pack_dir, bytes).await {
        if jar_links::release_is_gone(&meta).await {
            let folder = meta_folder_for(target.pack_dir, target.target_dir);
            let folder = if folder == "." { "" } else { &folder };
            log(format!(
                "🔁 El enlace de '{filename}' ya no existe: se guarda en tu servidor."
            ));
            if let Err(e) = own_mods::adopt_meta(&meta, target.pack_dir, folder, filename).await {
                let _ = tx.send(ServerEvent::Error {
                    message: format!("No pude reemplazar el enlace de '{filename}': {e:#}"),
                });
                return;
            }
            upload_own_jar(
                target.pack_dir,
                target.target_dir,
                target.id,
                filename,
                bytes,
                domain,
                tx,
            )
            .await;
            return;
        }
        let shown = meta.strip_prefix(target.pack_dir).unwrap_or(&meta);
        log(format!(
            "⏭️ '{filename}' ya está en el pack ({}); no se añade otra vez.",
            shown.display()
        ));
        // Por si faltaban dependencias de cuando se añadió (p. ej. un agente anterior).
        install_jar_dependencies(&bin, target.pack_dir, target.id, bytes, tx).await;
        let _ = tx.send(ServerEvent::Ack {
            ok: true,
            message: None,
        });
        return;
    }

    let meta_folder = meta_folder_for(target.pack_dir, target.target_dir);
    let backend = jar_links::PackwizBackend { bin };
    let jar = JarFile {
        name: filename,
        bytes,
        meta_folder: &meta_folder,
    };
    match jar_links::try_link(&backend, target.pack_dir, target.server_dir, &jar).await {
        LinkOutcome::Linked(source) => {
            log(format!("✅ '{filename}': desde {}.", source.label()));
            install_jar_dependencies(&backend.bin, target.pack_dir, target.id, bytes, tx).await;
            let _ = tx.send(ServerEvent::Ack {
                ok: true,
                message: None,
            });
        }
        LinkOutcome::Upload { reason } => {
            log(format!(
                "ℹ️ '{filename}' no se añade por enlace ({reason}); se sube a tu servidor."
            ));
            install_jar_dependencies(&backend.bin, target.pack_dir, target.id, bytes, tx).await;
            upload_own_jar(
                target.pack_dir,
                target.target_dir,
                target.id,
                filename,
                bytes,
                domain,
                tx,
            )
            .await;
        }
    }
}

/// Instala las dependencias que declara el mod y que el pack aún no tiene.
async fn install_jar_dependencies(
    bin: &Path,
    pack_dir: &Path,
    id: &str,
    jar: &[u8],
    tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let slugs = lumineria_common::modinfo::jar_dependencies(jar);
    super::dependencies::install_missing(bin, pack_dir, id, &slugs, tx).await;
}

/// Carpeta del pack donde va el `.pw.toml` (`.` para la raíz).
fn meta_folder_for(pack_dir: &Path, target_dir: &Path) -> String {
    target_dir
        .strip_prefix(pack_dir)
        .ok()
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        .filter(|rel| !rel.is_empty())
        .unwrap_or_else(|| ".".to_string())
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
            log(format!("✅ '{filename}': subido a tu servidor."));
            let _ = tx.send(ServerEvent::Ack {
                ok: true,
                message: None,
            });
        }
        Err(e) => log(format!("❌ {e}")),
    }
}
