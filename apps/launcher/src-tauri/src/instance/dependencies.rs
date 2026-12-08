//! Dependencias que declaran los jars de `mods/` en las instancias propias (también los
//! puestos a mano). Lo que falte se baja de Modrinth con las mismas protecciones que
//! `user_mods`. Nada de esto impide jugar: lo que no se resuelva se devuelve como aviso.

use super::user_mods::{
    checked_instance_dir, download_verified, is_official_profile, read_manifest, validation,
    write_manifest, UserMod,
    MAX_JAR_BYTES,
};
use crate::error::LauncherError;
use crate::{net, pathguard};
use lumineria_common::moddeps::{inspect_jar, missing_dependencies, JarInfo};
use lumineria_common::modrinth::{self, ResolvedVersion};
use serde::Serialize;
use std::collections::{BTreeSet, HashSet};
use std::io::Cursor;
use std::path::Path;
use std::time::Duration;

/// Rondas: una dependencia puede pedir otra.
const MAX_ROUNDS: usize = 3;
const MAX_INSTALLS: usize = 20;
const MAX_SCANNED_JARS: usize = 1000;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);

/// Evita que «instalar» y «jugar» escriban a la vez en la misma carpeta.
static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Debug, Default, Serialize)]
pub struct DependencyReport {
    pub installed: Vec<String>,
    pub missing: Vec<String>,
}

#[derive(Default)]
struct Scan {
    active: Vec<JarInfo>,
    /// Ids de los `.jar.disabled`: no se duplican, solo se avisa.
    disabled: BTreeSet<String>,
}

fn scan_mods(mods_dir: &Path, loader: &str) -> Scan {
    let mut scan = Scan::default();
    let Ok(entries) = std::fs::read_dir(mods_dir) else {
        return scan;
    };
    for entry in entries.flatten().take(MAX_SCANNED_JARS) {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        let disabled = name.ends_with(".jar.disabled");
        if !disabled && !name.ends_with(".jar") {
            continue;
        }
        let small_file = std::fs::metadata(entry.path())
            .is_ok_and(|m| m.is_file() && m.len() <= MAX_JAR_BYTES);
        if !small_file {
            continue;
        }
        let Ok(file) = std::fs::File::open(entry.path()) else {
            continue;
        };
        let Some(info) = inspect_jar(std::io::BufReader::new(file), Some(loader)) else {
            continue;
        };
        if disabled {
            scan.disabled.extend(info.provides);
        } else {
            scan.active.push(info);
        }
    }
    scan
}

/// Proyectos y loaders que se prueban: Quilt también carga mods de Fabric y usa su propia
/// versión de Fabric API (`qsl`).
fn candidates<'a>(slug: &'a str, loader: &'a str) -> Vec<(&'a str, &'a str)> {
    if loader != "quilt" {
        return vec![(slug, loader)];
    }
    let mut list = Vec::new();
    if slug == lumineria_common::modinfo::FABRIC_DEFAULT {
        list.push(("qsl", "quilt"));
    }
    list.extend([(slug, "quilt"), (slug, "fabric")]);
    list
}

/// El slug se deduce del id: solo vale el jar que de verdad aporta alguno de los ids pedidos.
fn provides_any(jar: &[u8], loader: &str, ids: &BTreeSet<String>) -> bool {
    inspect_jar(Cursor::new(jar), Some(loader))
        .is_some_and(|info| !info.provides.is_disjoint(ids))
}

enum Failure {
    Offline,
    Reason(String),
}

async fn resolve(
    slug: &str,
    mc_version: &str,
    loader: &str,
) -> Result<Option<ResolvedVersion>, Failure> {
    for (project, project_loader) in candidates(slug, loader) {
        match modrinth::resolve_latest(net::http_client(), project, mc_version, project_loader).await
        {
            Ok(Some(version)) => return Ok(Some(version)),
            Ok(None) => {}
            // Un 404 es «no existe con ese nombre», no falta de conexión.
            Err(e) if e.contains("404") => {}
            Err(_) => return Err(Failure::Offline),
        }
    }
    Ok(None)
}

async fn install_one(
    dir: &Path,
    slug: &str,
    ids: &BTreeSet<String>,
    mc_version: &str,
    loader: &str,
) -> Result<String, Failure> {
    let reason = |text: &str| Failure::Reason(text.to_string());
    let version = resolve(slug, mc_version, loader)
        .await?
        .ok_or_else(|| reason("no está en Modrinth para esta versión y loader"))?;
    let filename = modrinth::safe_filename(&version.file.filename)
        .ok_or_else(|| reason("nombre de archivo no válido"))?;
    let target = dir.join("mods").join(&filename);
    if target.exists() {
        return Err(reason("ya hay un archivo con ese nombre en mods/"));
    }
    let bytes = tokio::time::timeout(
        DOWNLOAD_TIMEOUT,
        download_verified(&version.file.url, &version.file.sha1),
    )
    .await
    .map_err(|_| Failure::Offline)?
    .map_err(|e| Failure::Reason(e.to_string()))?;
    if !provides_any(&bytes, loader, ids) {
        return Err(reason("lo que hay en Modrinth con ese nombre es otro mod"));
    }
    let write_error = |e: std::io::Error| Failure::Reason(e.to_string());
    tokio::fs::write(&target, &bytes)
        .await
        .map_err(write_error)?;

    let project_id = if version.project_id.is_empty() {
        slug.to_string()
    } else {
        version.project_id
    };
    let mut manifest = read_manifest(dir);
    manifest.retain(|m| m.project_id != project_id);
    manifest.push(UserMod {
        project_id,
        title: slug.to_string(),
        icon_url: None,
        filename: filename.clone(),
        version: version.version_number,
        is_dependency: true,
    });
    write_manifest(dir, &manifest).map_err(|e| Failure::Reason(e.to_string()))?;
    Ok(format!("{slug} ({filename})"))
}

async fn install_missing(dir: &Path, mc_version: &str, loader: &'static str) -> DependencyReport {
    let mut report = DependencyReport::default();
    let mut tried: HashSet<String> = HashSet::new();
    let mut offline = false;

    // La ronda extra solo informa de lo que quede más allá del límite de profundidad.
    for round in 0..=MAX_ROUNDS {
        let mods_dir = dir.join("mods");
        let Ok(scan) = tokio::task::spawn_blocking(move || scan_mods(&mods_dir, loader)).await
        else {
            report
                .missing
                .push("No se pudieron leer los mods de la instancia.".into());
            break;
        };
        let mut progressed = false;
        for (slug, ids) in missing_dependencies(&scan.active) {
            if !tried.insert(slug.clone()) {
                continue;
            }
            if !ids.is_disjoint(&scan.disabled) {
                report.missing.push(format!("{slug}: está desactivado"));
            } else if offline {
                report.missing.push(format!("{slug}: sin conexión"));
            } else if round == MAX_ROUNDS || report.installed.len() >= MAX_INSTALLS {
                report
                    .missing
                    .push(format!("{slug}: demasiadas dependencias seguidas"));
            } else {
                match install_one(dir, &slug, &ids, mc_version, loader).await {
                    Ok(line) => {
                        report.installed.push(line);
                        progressed = true;
                    }
                    Err(Failure::Offline) => {
                        offline = true;
                        report.missing.push(format!("{slug}: sin conexión"));
                    }
                    Err(Failure::Reason(why)) => report.missing.push(format!("{slug}: {why}")),
                }
            }
        }
        if !progressed {
            break;
        }
    }
    report
}

/// Revisa una instancia propia e instala lo que falte. En las publicadas no hace nada.
#[tauri::command]
pub async fn ensure_mod_dependencies(
    app: tauri::AppHandle,
    profile_id: String,
    instance_dir: String,
    mc_version: String,
    loader_name: String,
) -> Result<DependencyReport, LauncherError> {
    pathguard::validate_id(&profile_id).map_err(validation)?;
    let Some(loader) = modrinth::loader_slug(&loader_name) else {
        return Ok(DependencyReport::default());
    };
    if is_official_profile(&app, &profile_id) {
        return Ok(DependencyReport::default());
    }
    let dir = checked_instance_dir(&app, &instance_dir)?;
    let _guard = LOCK.lock().await;
    Ok(install_missing(&dir, &mc_version, loader).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quilt_prueba_tambien_fabric() {
        assert_eq!(candidates("geckolib", "forge"), [("geckolib", "forge")]);
        assert_eq!(
            candidates("fabric-api", "quilt"),
            [
                ("qsl", "quilt"),
                ("fabric-api", "quilt"),
                ("fabric-api", "fabric")
            ]
        );
    }

    #[test]
    fn sin_carpeta_de_mods_no_falta_nada() {
        let scan = scan_mods(Path::new("/no/existe/lumineria"), "fabric");
        assert!(scan.active.is_empty() && scan.disabled.is_empty());
    }
}
