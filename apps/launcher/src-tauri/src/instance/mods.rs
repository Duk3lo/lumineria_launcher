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

pub fn resource_packs_dir(instance_dir: &str) -> PathBuf {
    PathBuf::from(instance_dir).join("resourcepacks")
}

pub fn is_resource_pack_file(filename: &str) -> bool {
    filename.ends_with(".zip") || filename.ends_with(".zip.disabled")
}

pub fn strip_resource_pack_suffix(filename: &str) -> String {
    filename
        .trim_end_matches(".disabled")
        .trim_end_matches(".zip")
        .to_string()
}

#[tauri::command(async)]
pub fn list_resource_packs(instance_dir: String) -> Result<Vec<ModEntry>, LauncherError> {
    let dir = resource_packs_dir(&instance_dir);
    if !dir.exists() {
        fs::create_dir_all(&dir)?;
        return Ok(vec![]);
    }

    let mut out = Vec::new();
    for entry in fs::read_dir(&dir)?.flatten() {
        if !entry.path().is_file() {
            continue;
        }
        let filename = entry.file_name().to_string_lossy().to_string();
        if !is_resource_pack_file(&filename) {
            continue;
        }

        out.push(ModEntry {
            filename: filename.clone(),
            display_name: strip_resource_pack_suffix(&filename),
            enabled: filename.ends_with(".zip"),
            size_kb: entry.metadata().map(|m| m.len() / 1024).unwrap_or(0),
        });
    }
    out.sort_by_key(|a| a.display_name.to_lowercase());
    Ok(out)
}

#[tauri::command(async)]
pub fn toggle_resource_pack(
    instance_dir: String,
    filename: String,
    enable: bool,
) -> Result<String, LauncherError> {
    let dir = resource_packs_dir(&instance_dir);
    let current = dir.join(&filename);
    if !current.exists() {
        return Err(LauncherError::NotFound(format!(
            "Archivo {} no existe",
            filename
        )));
    }

    let base = strip_resource_pack_suffix(&filename);
    let new_file = if enable {
        format!("{}.zip", base)
    } else {
        format!("{}.zip.disabled", base)
    };
    let new_path = dir.join(&new_file);

    if current != new_path {
        fs::rename(&current, &new_path)?;
    }
    Ok(new_file)
}
