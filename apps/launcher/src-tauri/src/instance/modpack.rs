//! Instalación de modpacks de Modrinth (`.mrpack`) como instancias propias.
//!
//! Todo lo que trae el paquete es ajeno: las rutas pasan por `pathguard::safe_relative`,
//! las descargas solo salen de los hosts que admite la especificación y se comprueban
//! sus firmas, y hay topes de tamaño. Se instala en una carpeta temporal que solo se
//! renombra a la definitiva si todo salió bien.

use crate::error::LauncherError;
use crate::{net, pathguard};
use futures_util::{StreamExt, TryStreamExt};
use lumineria_common::modrinth::{self, SearchPage};
pub use lumineria_common::mrpack::PackInfo;
use lumineria_common::mrpack::{
    self, is_allowed_url, IndexFile, MAX_FILE_BYTES, MAX_OVERRIDE_BYTES, MAX_PACK_BYTES,
};
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use tauri::Emitter;

const PARALLEL_DOWNLOADS: usize = 8;
/// Carpetas que gestiona el launcher: un paquete no puede colar su propio juego.
const RESERVED_DIRS: [&str; 3] = ["versions", "libraries", "runtime"];

fn invalid(message: impl Into<String>) -> LauncherError {
    LauncherError::Validation(message.into())
}

fn relative_target(path: &str) -> Result<PathBuf, LauncherError> {
    let relative = pathguard::safe_relative(path).map_err(invalid)?;
    let first = path.split('/').next().unwrap_or_default();
    if RESERVED_DIRS.iter().any(|d| d.eq_ignore_ascii_case(first)) {
        return Err(invalid(format!(
            "El paquete intenta escribir en una carpeta del launcher: {path:?}"
        )));
    }
    Ok(relative)
}

/// Índice validado sin lo que es solo de servidor.
fn parse_index(text: &str) -> Result<(PackInfo, Vec<IndexFile>), LauncherError> {
    let (info, files) = mrpack::parse_index(text, IndexFile::client_supported).map_err(invalid)?;
    if info.loader == "quilt" {
        return Err(invalid("El launcher no soporta «quilt-loader»."));
    }
    for file in &files {
        relative_target(&file.path)?;
        if !file.downloads.iter().any(|u| is_allowed_url(u)) {
            return Err(invalid(format!(
                "«{}» se descarga desde un sitio no permitido.",
                file.path
            )));
        }
    }
    Ok((info, files))
}

/// Descarga `url` a `dest` sin pasar de `max` bytes y comprueba las dos firmas.
async fn download_to(
    url: &str,
    dest: &Path,
    hashes: (&str, &str),
    max: u64,
) -> Result<u64, LauncherError> {
    mrpack::download_verified(net::download_client(), url, dest, hashes, max)
        .await
        .map_err(LauncherError::Network)
}

async fn download_index_file(file: &IndexFile, root: &Path) -> Result<(), LauncherError> {
    let dest = root.join(relative_target(&file.path)?);
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    // El tamaño declarado ya está acotado; si falta, vale el tope por archivo.
    let max = match file.file_size {
        0 => MAX_FILE_BYTES,
        n => n,
    };
    let mut last = invalid("Sin descargas permitidas.");
    for url in file.downloads.iter().filter(|u| is_allowed_url(u)) {
        match download_to(url, &dest, (&file.hashes.sha1, &file.hashes.sha512), max).await {
            Ok(_) => return Ok(()),
            Err(e) => last = e,
        }
    }
    Err(LauncherError::Network(format!(
        "No se pudo descargar «{}»: {last}",
        file.path
    )))
}

fn open_pack<R: Read + Seek>(reader: R) -> Result<zip::ZipArchive<R>, LauncherError> {
    mrpack::open_pack(reader).map_err(invalid)
}

fn read_index<R: Read + Seek>(archive: &mut zip::ZipArchive<R>) -> Result<String, LauncherError> {
    mrpack::read_index(archive).map_err(invalid)
}

/// Extrae `overrides/` y después `client-overrides/` (que pisa al anterior).
fn extract_overrides<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    root: &Path,
    max_bytes: u64,
) -> Result<(), LauncherError> {
    let mut remaining = max_bytes;
    for prefix in ["overrides/", "client-overrides/"] {
        mrpack::for_each_override(archive, prefix, |rest, is_dir, content| {
            let io = |e: std::io::Error| e.to_string();
            let target = root.join(relative_target(rest).map_err(|e| e.to_string())?);
            if is_dir {
                return std::fs::create_dir_all(&target).map_err(io);
            }
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(io)?;
            }
            let mut out = std::fs::File::create(&target).map_err(io)?;
            mrpack::copy_limited(content, &mut out, &mut remaining)
        })
        .map_err(invalid)?;
    }
    Ok(())
}

/// Carpeta temporal que se borra sola si la instalación no llega al final.
struct Staging(PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn blocking<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, LauncherError> + Send + 'static,
) -> Result<T, LauncherError> {
    tokio::task::spawn_blocking(task)
        .await
        .map_err(|e| LauncherError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn modrinth_search_modpacks(
    query: String,
    offset: u32,
) -> Result<SearchPage, LauncherError> {
    modrinth::search_modpacks(net::http_client(), &query, offset, 12)
        .await
        .map_err(LauncherError::Network)
}

/// Descarga e instala el modpack en `instances/<instance_id>`, que no debe existir.
/// El perfil lo guarda después el frontend, igual que con las instancias propias.
#[tauri::command]
pub async fn install_modrinth_modpack(
    app: tauri::AppHandle,
    project_id: String,
    instance_id: String,
) -> Result<PackInfo, LauncherError> {
    if !mrpack::is_valid_modrinth_id(&project_id) {
        return Err(invalid("Identificador de proyecto no válido."));
    }
    pathguard::validate_id(&instance_id).map_err(invalid)?;
    if instance_id.starts_with('.') {
        return Err(invalid("Identificador de instancia no válido."));
    }
    let instances = pathguard::app_base_dir(&app).join("instances");
    tokio::fs::create_dir_all(&instances).await?;
    let final_dir = pathguard::ensure_within(
        &instances.join(&instance_id),
        std::slice::from_ref(&instances),
    )
    .map_err(invalid)?;
    if final_dir.symlink_metadata().is_ok() {
        return Err(invalid("Ya existe una instancia con ese identificador."));
    }

    let progress = |done: usize, total: usize| {
        let _ = app.emit(
            "modpack-progress",
            serde_json::json!({ "instanceId": instance_id, "done": done, "total": total }),
        );
    };

    let pack = modrinth::resolve_modpack(net::http_client(), &project_id, None)
        .await
        .map_err(LauncherError::Network)?
        .ok_or_else(|| invalid("Este modpack no tiene ninguna versión estable."))?;
    if !modrinth::is_trusted_download(&pack.url) {
        return Err(invalid("La descarga no viene del CDN de Modrinth."));
    }

    let work_path = instances.join(format!(".{instance_id}.part"));
    tokio::fs::create_dir(&work_path).await?;
    let work = Staging(work_path);
    let root = work.0.join("instance");
    tokio::fs::create_dir(&root).await?;
    let pack_path = work.0.join("pack.mrpack");
    download_to(
        &pack.url,
        &pack_path,
        (&pack.sha1, &pack.sha512),
        MAX_PACK_BYTES,
    )
    .await?;

    let path = pack_path.clone();
    let (info, files) = blocking(move || {
        let mut archive = open_pack(std::fs::File::open(path)?)?;
        parse_index(&read_index(&mut archive)?)
    })
    .await?;

    let total = files.len();
    let done = AtomicUsize::new(0);
    progress(0, total);
    // Se crean aquí (no en un `.map` del stream) para que el comando siga siendo `Send`.
    let downloads: Vec<_> = files
        .iter()
        .map(|file| download_index_file(file, &root))
        .collect();
    futures_util::stream::iter(downloads)
        .buffer_unordered(PARALLEL_DOWNLOADS)
        .try_for_each(|()| {
            progress(done.fetch_add(1, Ordering::Relaxed) + 1, total);
            std::future::ready(Ok(()))
        })
        .await?;

    let target = root.clone();
    blocking(move || {
        let mut archive = open_pack(std::fs::File::open(pack_path)?)?;
        extract_overrides(&mut archive, &target, MAX_OVERRIDE_BYTES)
    })
    .await?;

    tokio::fs::rename(&root, &final_dir).await?;
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    fn index(files: serde_json::Value, deps: serde_json::Value) -> String {
        serde_json::json!({
            "formatVersion": 1, "game": "minecraft", "name": "Pack", "versionId": "1",
            "files": files, "dependencies": deps
        })
        .to_string()
    }

    fn file(path: &str, url: &str, client: &str) -> serde_json::Value {
        serde_json::json!({
            "path": path, "downloads": [url], "fileSize": 10,
            "hashes": {"sha1": "a", "sha512": "b"},
            "env": {"client": client, "server": "required"}
        })
    }

    const URL: &str = "https://cdn.modrinth.com/data/x/a.jar";

    #[test]
    fn el_indice_da_versiones_y_omite_lo_de_servidor() {
        let text = index(
            serde_json::json!([
                file("mods/a.jar", URL, "required"),
                file("mods/s.jar", URL, "unsupported"),
            ]),
            serde_json::json!({"minecraft": "1.21.1", "fabric-loader": "0.16.0"}),
        );
        let (info, files) = parse_index(&text).unwrap();
        assert_eq!(info.mc_version, "1.21.1");
        assert_eq!(info.loader, "fabric");
        assert_eq!(info.loader_version.as_deref(), Some("0.16.0"));
        assert_eq!(files.len(), 1);

        let vanilla = index(
            serde_json::json!([]),
            serde_json::json!({"minecraft": "1.21"}),
        );
        assert_eq!(parse_index(&vanilla).unwrap().0.loader, "vanilla");
    }

    #[test]
    fn el_indice_rechaza_rutas_sitios_y_loaders_no_permitidos() {
        let mc = || serde_json::json!({"minecraft": "1.21.1"});
        for path in [
            "../x.jar",
            "/tmp/x",
            "C:/x",
            "mods\\..\\x",
            "versions/1/1.json",
        ] {
            let text = index(serde_json::json!([file(path, URL, "required")]), mc());
            assert!(parse_index(&text).is_err(), "{path}");
        }
        for url in [
            "http://cdn.modrinth.com/a.jar",
            "https://evil.com/a.jar",
            "https://cdn.modrinth.com.evil.com/a.jar",
            "https://github.com@evil.com/a.jar",
            "file:///etc/passwd",
        ] {
            let text = index(
                serde_json::json!([file("mods/a.jar", url, "required")]),
                mc(),
            );
            assert!(parse_index(&text).is_err(), "{url}");
        }
        for deps in [
            serde_json::json!({"minecraft": "1.21.1", "quilt-loader": "1"}),
            serde_json::json!({"minecraft": "../1"}),
            serde_json::json!({"forge": "47.2.0"}),
        ] {
            assert!(parse_index(&index(serde_json::json!([]), deps)).is_err());
        }
    }

    fn zip_with(entries: &[(&str, &str)], link: Option<&str>) -> zip::ZipArchive<Cursor<Vec<u8>>> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, body) in entries {
            writer
                .start_file(*name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(body.as_bytes()).unwrap();
        }
        if let Some(name) = link {
            writer
                .add_symlink(name, "/etc", SimpleFileOptions::default())
                .unwrap();
        }
        open_pack(writer.finish().unwrap()).unwrap()
    }

    #[test]
    fn client_overrides_pisa_a_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let mut zip = zip_with(
            &[
                ("client-overrides/config/a.txt", "cliente"),
                ("overrides/config/a.txt", "base"),
                ("server-overrides/s.txt", "no"),
            ],
            None,
        );
        extract_overrides(&mut zip, dir.path(), 1000).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join("config/a.txt")).unwrap(),
            "cliente"
        );
        assert!(!dir.path().join("s.txt").exists());
    }

    #[test]
    fn la_extraccion_rechaza_zip_slip_symlinks_y_bombas() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("instance");
        for name in [
            "overrides/../fuera.txt",
            "overrides//etc/x",
            "overrides/C:/x",
        ] {
            let mut zip = zip_with(&[(name, "x")], None);
            assert!(extract_overrides(&mut zip, &root, 1000).is_err(), "{name}");
        }
        assert!(!dir.path().join("fuera.txt").exists());
        let mut link = zip_with(&[], Some("overrides/enlace"));
        assert!(extract_overrides(&mut link, &root, 1000).is_err());
        let mut big = zip_with(&[("overrides/a", "123456")], None);
        assert!(extract_overrides(&mut big, &root, 5).is_err());
    }

    #[test]
    fn id_de_proyecto() {
        assert!(mrpack::is_valid_modrinth_id("1KVo5zza"));
        for bad in ["", "../x", "a/b", "a?b", "a%2e"] {
            assert!(!mrpack::is_valid_modrinth_id(bad), "{bad}");
        }
    }
}
