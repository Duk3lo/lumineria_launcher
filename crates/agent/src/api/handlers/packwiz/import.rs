//! Importa un modpack de Modrinth al pack de un servidor: los mods se añaden con packwiz
//! por proyecto y versión exactos; de los overrides solo se copia configuración y recursos,
//! sin pisar nunca lo que ya hay.

use super::init::{ensure_packwiz_ready, refresh_or_warn};
use super::mods::{snapshot_pw_tomls, JAR_LOCK};
use crate::api::state::AppState;
use crate::api::utils::{http_client, EnvFile};
use crate::validation;
use lumineria_common::mrpack::{self, IndexFile, PackInfo};
use lumineria_common::{modinfo, modrinth};
use protocol::ServerEvent;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use tokio::sync::mpsc;

/// Carpetas de los overrides que se copian al pack.
const OVERRIDE_DIRS: [&str; 9] = [
    "config",
    "defaultconfigs",
    "kubejs",
    "scripts",
    "openloader",
    "datapacks",
    "global_packs",
    "resourcepacks",
    "shaderpacks",
];
/// Carpetas del índice donde puede ir la ficha de algo de Modrinth.
const META_DIRS: [&str; 4] = ["mods", "resourcepacks", "shaderpacks", "datapacks"];

#[derive(Debug, PartialEq, Eq)]
struct Planned {
    path: String,
    folder: String,
    project: String,
    version: String,
    side: &'static str,
}

/// El modpack tiene que ser para el mismo Minecraft y loader que el servidor.
fn check_compatible(info: &PackInfo, server_mc: &str, server_type: &str) -> Result<(), String> {
    if info.mc_version == server_mc && info.loader.eq_ignore_ascii_case(server_type) {
        return Ok(());
    }
    Err(format!(
        "«{}» es para Minecraft {} con {}, y el servidor usa {server_mc} con {server_type}. No se ha importado nada.",
        info.title, info.mc_version, info.loader
    ))
}

/// Separa lo que se puede añadir desde Modrinth de lo que se omite.
fn plan(files: &[IndexFile]) -> (Vec<Planned>, Vec<String>) {
    let mut planned = Vec::new();
    let mut skipped = Vec::new();
    for file in files {
        if file.path.ends_with(".disabled") {
            skipped.push(format!("{} (desactivado)", file.path));
            continue;
        }
        let ids = file.downloads.iter().find_map(|u| mrpack::modrinth_ids(u));
        let folder = file.path.rsplit_once('/').map_or("", |p| p.0);
        let top = folder.split('/').next().unwrap_or_default();
        match ids {
            Some((project, version)) if META_DIRS.contains(&top) => planned.push(Planned {
                path: file.path.clone(),
                folder: folder.to_string(),
                project: project.to_string(),
                version: version.to_string(),
                side: match (file.client_supported(), file.server_supported()) {
                    (false, _) => "server",
                    (_, false) => "client",
                    _ => "both",
                },
            }),
            Some(_) => skipped.push(format!("{} (carpeta no admitida)", file.path)),
            None => skipped.push(format!("{} (no es de Modrinth)", file.path)),
        }
    }
    (planned, skipped)
}

/// ¿Es un archivo de override que se puede copiar al pack? Nunca jars ni fichas de packwiz.
fn is_copyable(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    rel.split_once('/')
        .is_some_and(|(top, _)| OVERRIDE_DIRS.contains(&top))
        && !lower.ends_with(".jar")
        && !lower.ends_with(".pw.toml")
}

/// ¿Algún tramo ya existente de `rel` es un enlace simbólico (podría salir del pack)?
fn crosses_symlink(root: &Path, rel: &Path) -> bool {
    let mut current = root.to_path_buf();
    rel.components().any(|part| {
        current.push(part);
        current
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink())
    })
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Copied {
    written: usize,
    /// Ya estaban en el pack: se conservan los del pack.
    kept: Vec<String>,
    skipped: Vec<String>,
}

/// Los overrides específicos van primero: como nada se pisa, mandan sobre `overrides/`.
fn copy_overrides<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    pack_dir: &Path,
    max_bytes: u64,
) -> Result<Copied, String> {
    let mut result = Copied::default();
    let mut remaining = max_bytes;
    let mut seen = HashSet::new();
    for prefix in ["server-overrides/", "client-overrides/", "overrides/"] {
        mrpack::for_each_override(archive, prefix, |rel, is_dir, content| {
            if is_dir || !seen.insert(rel.to_lowercase()) {
                return Ok(());
            }
            if !is_copyable(rel) {
                result.skipped.push(rel.to_string());
                return Ok(());
            }
            let relative = mrpack::safe_relative(rel)?;
            if crosses_symlink(pack_dir, &relative) {
                result.skipped.push(rel.to_string());
                return Ok(());
            }
            let target = pack_dir.join(relative);
            let io = |e: std::io::Error| format!("No pude copiar '{rel}': {e}");
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(io)?;
            }
            match std::fs::File::create_new(&target) {
                Ok(mut out) => {
                    mrpack::copy_limited(content, &mut out, &mut remaining)?;
                    result.written += 1;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    result.kept.push(rel.to_string());
                }
                Err(e) => return Err(io(e)),
            }
            Ok(())
        })?;
    }
    Ok(result)
}

/// Id de proyecto de Modrinth → ficha `.pw.toml` del pack.
async fn modrinth_metas(pack_dir: &Path) -> HashMap<String, (PathBuf, String)> {
    snapshot_pw_tomls(pack_dir)
        .await
        .into_iter()
        .filter_map(|(path, bytes)| {
            let text = String::from_utf8(bytes).ok()?;
            Some((modinfo::source_of(&text).modrinth_id?, (path, text)))
        })
        .collect()
}

async fn add_exact(bin: &Path, pack_dir: &Path, item: &Planned) -> Result<(), String> {
    if crosses_symlink(pack_dir, Path::new(&item.folder)) {
        return Err("la carpeta destino es un enlace".into());
    }
    let out = tokio::process::Command::new(bin)
        .args(["modrinth", "add", "--project-id", &item.project])
        .args(["--version-id", &item.version])
        .args(["--meta-folder", &item.folder, "-y"])
        .current_dir(pack_dir)
        .output()
        .await
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    let text = [&out.stderr, &out.stdout]
        .map(|b| String::from_utf8_lossy(b).trim().to_string())
        .join(" ");
    Err(text.trim().to_string())
}

pub(crate) enum PackSource {
    Modrinth {
        project_id: String,
        version_id: String,
    },
    Local(String),
}

pub(crate) async fn import_modpack(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    source: PackSource,
) {
    let tx = tx.clone();
    let server_dir = state.root.join(&id);
    tokio::spawn(async move {
        let event = match run(&tx, &server_dir, &id, source).await {
            Ok(summary) => ServerEvent::Ack {
                ok: true,
                message: Some(summary),
            },
            Err(message) => ServerEvent::Error { message },
        };
        let _ = tx.send(event);
    });
}

async fn run(
    tx: &mpsc::UnboundedSender<ServerEvent>,
    server_dir: &Path,
    id: &str,
    source: PackSource,
) -> Result<String, String> {
    let progress = |step: String, percentage: u8| {
        let _ = tx.send(ServerEvent::InstallProgress {
            id: id.to_string(),
            step,
            percentage,
        });
    };
    let log = |line: String| {
        let _ = tx.send(ServerEvent::PackwizLog {
            id: id.to_string(),
            line,
        });
    };
    let env_data = tokio::fs::read_to_string(server_dir.join("server.env"))
        .await
        .map_err(|e| format!("No pude leer la configuración del servidor: {e}"))?;
    let env = EnvFile::parse(&env_data);

    let work = tempfile::tempdir().map_err(|e| e.to_string())?;
    let pack_path = work.path().join("pack.mrpack");
    let local = matches!(source, PackSource::Local(_));
    match source {
        PackSource::Local(encoded) => {
            use base64::{engine::general_purpose::STANDARD, Engine as _};
            progress("Leyendo el modpack local".into(), 0);
            let bytes = STANDARD
                .decode(encoded)
                .map_err(|_| "Contenido del modpack no válido.")?;
            if bytes.len() > protocol::MAX_LOCAL_PACK {
                return Err("El pack supera el límite del agente.".into());
            }
            tokio::fs::write(&pack_path, bytes)
                .await
                .map_err(|e| e.to_string())?;
        }
        PackSource::Modrinth {
            project_id,
            version_id,
        } => {
            validation::validate_modrinth_id(&project_id).map_err(|e| e.to_string())?;
            validation::validate_modrinth_id(&version_id).map_err(|e| e.to_string())?;
            progress("Descargando el modpack".into(), 0);
            let file = modrinth::modpack_version(http_client(), &version_id)
                .await?
                .filter(|f| f.project_id == project_id)
                .ok_or("Esa versión del modpack no existe o no es estable.")?;
            if !modrinth::is_trusted_download(&file.url) {
                return Err("La descarga no viene del CDN de Modrinth.".into());
            }
            mrpack::download_verified(
                http_client(),
                &file.url,
                &pack_path,
                (&file.sha1, &file.sha512),
                mrpack::MAX_PACK_BYTES,
            )
            .await?;
        }
    }

    let archive_file = std::fs::File::open(&pack_path).map_err(|e| e.to_string())?;
    let mut archive = mrpack::open_pack(archive_file)?;
    let (info, files) = mrpack::parse_index(&mrpack::read_index(&mut archive)?, |f| {
        f.client_supported() || f.server_supported()
    })?;
    if local {
        for prefix in ["overrides/", "client-overrides/", "server-overrides/"] {
            mrpack::for_each_override(&mut archive, prefix, |name, dir, _| {
                if !dir && !mrpack::server_config(name) {
                    return Err("El envío local contiene archivos no admitidos.".into());
                }
                Ok(())
            })?;
        }
    }
    check_compatible(
        &info,
        env.get("MC_VERSION").unwrap_or_default(),
        env.get("SERVER_TYPE").unwrap_or_default(),
    )?;
    let (planned, mut skipped) = plan(&files);

    let pack_dir = server_dir.join("packwiz");
    let bin = ensure_packwiz_ready(server_dir, &pack_dir, id, tx)
        .await
        .ok_or("No se pudo preparar packwiz; revisa el log.")?;
    let _guard = JAR_LOCK.lock().await;
    log(format!("> Importando el modpack «{}»...", info.title));

    // Lo que ya estaba antes de importar se respeta (versión incluida).
    let before = modrinth_metas(&pack_dir).await;
    let total = planned.len();
    let (mut added, mut failed) = (Vec::new(), 0);
    for (i, item) in planned.iter().enumerate() {
        progress(
            format!("Añadiendo mods ({}/{total})", i + 1),
            (i * 90 / total.max(1)) as u8,
        );
        if before.contains_key(&item.project) {
            log(format!(
                "⏭️ {} ya estaba en el pack: se conserva su versión.",
                item.path
            ));
            continue;
        }
        match add_exact(&bin, &pack_dir, item).await {
            Ok(()) => added.push(item),
            Err(e) => {
                failed += 1;
                log(format!("❌ {}: {e}", item.path));
            }
        }
    }

    let metas = modrinth_metas(&pack_dir).await;
    for item in &added {
        if let Some((path, text)) = metas.get(&item.project) {
            if let Err(e) = tokio::fs::write(path, super::sides::with_side(text, item.side)).await {
                log(format!("⚠️ No pude fijar el lado de {}: {e}", item.path));
            }
        }
    }

    progress("Copiando la configuración".into(), 90);
    let target = pack_dir.clone();
    let copied = tokio::task::spawn_blocking(move || {
        copy_overrides(
            &mut archive,
            &target,
            if local {
                32 * 1024 * 1024
            } else {
                mrpack::MAX_OVERRIDE_BYTES
            },
        )
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    // También si la copia falla: lo ya añadido tiene que quedar indexado.
    refresh_or_warn(&pack_dir, id, tx).await;
    let copied = copied?;

    skipped.extend(copied.skipped);
    for path in &skipped {
        log(format!("⚠️ Omitido: {path}"));
    }
    for path in &copied.kept {
        log(format!("⚠️ Ya existía y no se ha tocado: {path}"));
    }
    let summary = format!(
        "Modpack «{}» importado: {} añadidos, {failed} con error, {} archivos copiados, {} ya existentes, {} omitidos.",
        info.title,
        added.len(),
        copied.written,
        copied.kept.len(),
        skipped.len()
    );
    progress("Modpack importado".into(), 100);
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    fn info() -> PackInfo {
        PackInfo {
            title: "P".into(),
            mc_version: "1.21.1".into(),
            loader: "neoforge".into(),
            loader_version: None,
        }
    }

    #[test]
    fn solo_vale_el_mismo_minecraft_y_loader() {
        assert!(check_compatible(&info(), "1.21.1", "neoforge").is_ok());
        assert!(check_compatible(&info(), "1.20.1", "neoforge").is_err());
        assert!(check_compatible(&info(), "1.21.1", "fabric").is_err());
        assert!(check_compatible(&info(), "", "").is_err());
    }

    #[test]
    fn el_plan_respeta_lados_y_omite_lo_ajeno() {
        let file = |path: &str, url: &str, client: &str, server: &str| -> IndexFile {
            serde_json::from_value(serde_json::json!({
                "path": path, "downloads": [url], "hashes": {"sha1": "a", "sha512": "b"},
                "env": {"client": client, "server": server}
            }))
            .unwrap()
        };
        let cdn = "https://cdn.modrinth.com/data/PPPP/versions/VVVV/a.jar";
        let (planned, skipped) = plan(&[
            file("mods/a.jar", cdn, "required", "unsupported"),
            file("mods/b.jar", cdn, "unsupported", "required"),
            file(
                "mods/c.jar",
                "https://github.com/a/b.jar",
                "required",
                "required",
            ),
            file("raiz.jar", cdn, "required", "required"),
            file("mods/extra.jar.disabled", cdn, "required", "unsupported"),
        ]);
        let sides: Vec<_> = planned.iter().map(|p| p.side).collect();
        assert_eq!(sides, ["client", "server"]);
        assert_eq!(planned[0].version, "VVVV");
        assert_eq!(skipped.len(), 3);
    }

    fn zip_with(entries: &[(&str, &str)]) -> zip::ZipArchive<Cursor<Vec<u8>>> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, body) in entries {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(body.as_bytes()).unwrap();
        }
        mrpack::open_pack(writer.finish().unwrap()).unwrap()
    }

    #[test]
    fn los_overrides_no_pisan_ni_cuelan_mods() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("config")).unwrap();
        std::fs::write(dir.path().join("config/mio.toml"), "mio").unwrap();
        let mut zip = zip_with(&[
            ("overrides/config/a.toml", "base"),
            ("server-overrides/config/a.toml", "servidor"),
            ("overrides/config/mio.toml", "otro"),
            ("overrides/mods/x.jar", "x"),
            ("overrides/config/x.pw.toml", "x"),
            ("overrides/pack.toml", "x"),
        ]);
        let copied = copy_overrides(&mut zip, dir.path(), 1000).unwrap();
        let read = |p: &str| std::fs::read_to_string(dir.path().join(p)).unwrap();
        assert_eq!(read("config/a.toml"), "servidor");
        assert_eq!(read("config/mio.toml"), "mio");
        assert_eq!(copied.written, 1);
        assert_eq!(copied.kept, ["config/mio.toml"]);
        assert_eq!(copied.skipped.len(), 3);
        assert!(!dir.path().join("pack.toml").exists());
    }

    #[test]
    fn los_overrides_no_salen_del_pack_ni_explotan() {
        let dir = tempfile::tempdir().unwrap();
        let pack = dir.path().join("pack");
        std::fs::create_dir(&pack).unwrap();
        let mut slip = zip_with(&[("overrides/config/../../fuera", "x")]);
        assert!(copy_overrides(&mut slip, &pack, 1000).is_err());
        assert!(!dir.path().join("fuera").exists());
        let mut big = zip_with(&[("overrides/config/a", "123456")]);
        assert!(copy_overrides(&mut big, &pack, 5).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path(), pack.join("kubejs")).unwrap();
            let mut link = zip_with(&[("overrides/kubejs/a", "x")]);
            assert_eq!(copy_overrides(&mut link, &pack, 100).unwrap().written, 0);
            assert!(!dir.path().join("a").exists());
        }
    }
}
