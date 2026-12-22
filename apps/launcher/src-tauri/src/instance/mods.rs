use crate::{net, pathguard};
use lumineria_common::{modrinth, mrpack};
use std::io::{Cursor, Read, Write};
use tauri_plugin_dialog::DialogExt;

use crate::error::LauncherError;
use std::fs;
use std::path::PathBuf;

use crate::instance::models::ModEntry;

pub fn mods_dir(instance_dir: &str) -> PathBuf {
    PathBuf::from(instance_dir).join("mods")
}

pub fn is_mod_file(filename: &str) -> bool {
    filename.ends_with(".jar") || filename.ends_with(".jar.disabled")
}

pub fn strip_mod_suffix(filename: &str) -> String {
    filename
        .trim_end_matches(".disabled")
        .trim_end_matches(".jar")
        .to_string()
}

#[tauri::command(async)]
pub fn list_mods(instance_dir: String) -> Result<Vec<ModEntry>, LauncherError> {
    let dir = mods_dir(&instance_dir);
    if !dir.exists() {
        return Ok(vec![]);
    }

    let mut out = Vec::new();
    for entry in std::fs::read_dir(&dir)?.flatten() {
        if !entry.path().is_file() {
            continue;
        }
        let filename = entry.file_name().to_string_lossy().to_string();
        if !is_mod_file(&filename) {
            continue;
        }

        out.push(ModEntry {
            filename: filename.clone(),
            display_name: strip_mod_suffix(&filename),
            enabled: filename.ends_with(".jar"),
            size_kb: entry.metadata().map(|m| m.len() / 1024).unwrap_or(0),
        });
    }
    out.sort_by_key(|a| a.display_name.to_lowercase());
    Ok(out)
}

#[tauri::command(async)]
pub fn toggle_mod(
    instance_dir: String,
    filename: String,
    enable: bool,
) -> Result<String, LauncherError> {
    let dir = mods_dir(&instance_dir);
    let current = dir.join(&filename);
    if !current.exists() {
        return Err(LauncherError::NotFound(format!(
            "Archivo {} no existe",
            filename
        )));
    }

    let base = strip_mod_suffix(&filename);
    let new_file = if enable {
        format!("{}.jar", base)
    } else {
        format!("{}.jar.disabled", base)
    };
    let new_path = dir.join(&new_file);

    if current != new_path {
        std::fs::rename(&current, &new_path)?;
    }
    Ok(new_file)
}

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Content {
    Shaders,
    Resourcepacks,
}

impl Content {
    fn directory(self, app: &tauri::AppHandle, instance: &str) -> Result<PathBuf, LauncherError> {
        let root = pathguard::ensure_within_str(instance, &pathguard::allowed_roots(app))
            .map_err(LauncherError::Validation)?;
        let dir = root.join(match self {
            Self::Shaders => "shaderpacks",
            Self::Resourcepacks => "resourcepacks",
        });
        fs::create_dir_all(&dir)?;
        pathguard::ensure_within(&dir, &[root]).map_err(LauncherError::Validation)
    }
}

fn zip_name(name: &str) -> Result<(), LauncherError> {
    pathguard::validate_id(name).map_err(LauncherError::Validation)?;
    if name.starts_with('.') || !name.trim_end_matches(".disabled").ends_with(".zip") {
        return Err(LauncherError::Validation(
            "Se esperaba un archivo ZIP.".into(),
        ));
    }
    Ok(())
}

#[tauri::command(async)]
pub fn list_resource_packs(
    app: tauri::AppHandle,
    instance_dir: String,
    kind: Content,
) -> Result<Vec<ModEntry>, LauncherError> {
    let mut out = vec![];
    for entry in fs::read_dir(kind.directory(&app, &instance_dir)?)? {
        let entry = entry?;
        let filename = entry.file_name().to_string_lossy().into_owned();
        if !entry.file_type()?.is_file() || zip_name(&filename).is_err() {
            continue;
        }
        out.push(ModEntry {
            display_name: filename
                .trim_end_matches(".disabled")
                .trim_end_matches(".zip")
                .to_owned(),
            enabled: filename.ends_with(".zip"),
            size_kb: entry.metadata()?.len() / 1024,
            filename,
        });
    }
    out.sort_by_key(|a| a.display_name.to_lowercase());
    Ok(out)
}

fn existing(dir: PathBuf, filename: &str) -> Result<PathBuf, LauncherError> {
    zip_name(filename)?;
    let path = dir.join(filename);
    if !path.symlink_metadata()?.is_file() {
        return Err(LauncherError::Validation(
            "El paquete no es un archivo normal.".into(),
        ));
    }
    Ok(path)
}

#[tauri::command(async)]
pub fn toggle_resource_pack(
    app: tauri::AppHandle,
    instance_dir: String,
    kind: Content,
    filename: String,
    enable: bool,
) -> Result<(), LauncherError> {
    let dir = kind.directory(&app, &instance_dir)?;
    let current = existing(dir.clone(), &filename)?;
    let base = filename.trim_end_matches(".disabled");
    let target = dir.join(if enable {
        base.to_owned()
    } else {
        format!("{base}.disabled")
    });
    if target != current {
        if target.symlink_metadata().is_ok() {
            return Err(duplicate());
        }
        fs::rename(current, target)?;
    }
    Ok(())
}

#[tauri::command(async)]
pub fn remove_content(
    app: tauri::AppHandle,
    instance_dir: String,
    kind: Content,
    filename: String,
) -> Result<(), LauncherError> {
    fs::remove_file(existing(kind.directory(&app, &instance_dir)?, &filename)?)?;
    Ok(())
}

fn duplicate() -> LauncherError {
    LauncherError::Validation("Ya existe un paquete con ese nombre.".into())
}

const MAX_ZIP: u64 = 256 * 1024 * 1024;

fn save_zip(dir: PathBuf, kind: Content, name: &str, bytes: &[u8]) -> Result<(), LauncherError> {
    zip_name(name)?;
    if !name.ends_with(".zip") || bytes.len() as u64 > MAX_ZIP {
        return Err(LauncherError::Validation(
            "Elegí un ZIP de hasta 256 MiB.".into(),
        ));
    }
    let archive = mrpack::open_pack(Cursor::new(bytes)).map_err(LauncherError::Validation)?;
    let mut compatible = false;
    for entry in archive.file_names() {
        let p = entry.map_err(|e| LauncherError::Validation(e.to_string()))?;
        compatible |= match kind {
            Content::Shaders => p.starts_with("shaders/") && !p.ends_with('/'),
            Content::Resourcepacks => p == "pack.mcmeta",
        };
    }
    if !compatible {
        return Err(LauncherError::Validation(
            "El ZIP no corresponde a esta pestaña.".into(),
        ));
    }
    if dir
        .join(format!("{name}.disabled"))
        .symlink_metadata()
        .is_ok()
    {
        return Err(duplicate());
    }
    let path = dir.join(name);
    let mut file = fs::File::create_new(&path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            duplicate()
        } else {
            e.into()
        }
    })?;
    if let Err(e) = file.write_all(bytes).and_then(|_| file.flush()) {
        drop(file);
        fs::remove_file(path)?;
        return Err(e.into());
    }
    Ok(())
}

#[tauri::command(async)]
pub fn import_content(
    app: tauri::AppHandle,
    instance_dir: String,
    kind: Content,
) -> Result<(), LauncherError> {
    let Some(file) = app
        .dialog()
        .file()
        .add_filter("Paquete ZIP", &["zip"])
        .blocking_pick_file()
    else {
        return Ok(());
    };
    let path = file
        .into_path()
        .map_err(|e| LauncherError::Validation(e.to_string()))?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let mut bytes = Vec::new();
    fs::File::open(&path)?
        .take(MAX_ZIP + 1)
        .read_to_end(&mut bytes)?;
    save_zip(kind.directory(&app, &instance_dir)?, kind, name, &bytes)
}

#[tauri::command]
pub async fn search_content(
    kind: Content,
    query: String,
    mc_version: String,
) -> Result<modrinth::SearchPage, LauncherError> {
    pathguard::validate_id(&mc_version).map_err(LauncherError::Validation)?;
    let project = match kind {
        Content::Shaders => "shader",
        Content::Resourcepacks => "resourcepack",
    };
    let facets = serde_json::json!([
        [format!("project_type:{project}")],
        [format!("versions:{mc_version}")]
    ]);
    modrinth::run_search(
        net::http_client(),
        &query,
        &facets.to_string(),
        "downloads",
        0,
        20,
    )
    .await
    .map_err(LauncherError::Network)
}

#[tauri::command]
pub async fn install_content(
    app: tauri::AppHandle,
    instance_dir: String,
    kind: Content,
    project_id: String,
    mc_version: String,
) -> Result<(), LauncherError> {
    pathguard::validate_id(&mc_version).map_err(LauncherError::Validation)?;
    if !mrpack::is_valid_modrinth_id(&project_id) {
        return Err(LauncherError::Validation("Proyecto no válido.".into()));
    }
    let loaders: &[&str] = match kind {
        Content::Shaders => &["iris", "optifine"],
        Content::Resourcepacks => &["minecraft"],
    };
    for loader in loaders {
        if let Some(v) =
            modrinth::resolve_latest(net::http_client(), &project_id, &mc_version, loader)
                .await
                .map_err(LauncherError::Network)?
        {
            let bytes = super::user_mods::download_verified(&v.file.url, &v.file.sha1).await?;
            return save_zip(
                kind.directory(&app, &instance_dir)?,
                kind,
                &v.file.filename,
                &bytes,
            );
        }
    }
    Err(LauncherError::NotFound(
        "No hay versión compatible para esta instancia.".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn valida_tipo_ruta_y_duplicados() {
        let tmp = tempfile::tempdir().unwrap();
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("pack.mcmeta", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"{}").unwrap();
        let bytes = zip.finish().unwrap().into_inner();
        let save = |kind, name| save_zip(tmp.path().into(), kind, name, &bytes);
        assert!(save(Content::Shaders, "luz.zip").is_err());
        assert!(save(Content::Resourcepacks, "../luz.zip").is_err());
        save(Content::Resourcepacks, "luz.zip").unwrap();
        assert!(save(Content::Resourcepacks, "luz.zip").is_err());
    }
}
