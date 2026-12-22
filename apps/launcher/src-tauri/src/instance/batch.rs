//! Cambios locales limitados a instancias propias y a archivos normales.
use super::user_mods::{read_manifest, validation, write_manifest, MAX_JAR_BYTES};
use crate::{error::LauncherError, pathguard, AppState};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

type Result<T> = std::result::Result<T, LauncherError>;

pub(super) fn own(base: &Path, id: &str) -> Result<(PathBuf, Value)> {
    pathguard::validate_id(id).map_err(validation)?;
    let profiles: Value = serde_json::from_slice(&fs::read(base.join("profiles.json"))?)?;
    let p = &profiles[id];
    if id.starts_with('.')
        || !p["mc_version"].is_string()
        || p["is_official"] == true
        || p["is_local"] == true
        || p["packwiz_url"].as_str().is_some_and(|s| !s.is_empty())
    {
        return Err(validation(
            "Se necesita una instancia propia sin sincronización Packwiz.",
        ));
    }
    let root = base.join("instances").join(id);
    if pathguard::ensure_within(&root, &[base.to_owned()]).map_err(validation)? != root {
        return Err(validation("No se admiten enlaces en la instancia."));
    }
    Ok((root, p.clone()))
}

pub(super) fn idle(state: &AppState, id: &str) -> Result<()> {
    if state
        .running_processes
        .try_lock()
        .map_or(true, |items| items.contains_key(id))
        || state
            .preparing_cancel
            .try_lock()
            .map_or(true, |items| items.contains_key(id))
    {
        return Err(validation(
            "Cerrá el juego y esperá a que finalice la preparación.",
        ));
    }
    Ok(())
}

fn directory(root: &Path, folder: &str) -> Result<PathBuf> {
    if !matches!(folder, "mods" | "resourcepacks" | "shaderpacks") {
        return Err(validation("Categoría inválida."));
    }
    let dir = root.join(folder);
    if dir.symlink_metadata().is_ok_and(|m| !m.is_dir()) {
        return Err(validation("Carpeta no válida."));
    }
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn validate_name(folder: &str, name: &str) -> Result<()> {
    pathguard::validate_id(name).map_err(validation)?;
    let base = name.strip_suffix(".disabled").unwrap_or(name);
    let ext = if folder == "mods" { ".jar" } else { ".zip" };
    if base.starts_with('.') || !base.ends_with(ext) {
        return Err(validation("Extensión no válida."));
    }
    Ok(())
}

fn copy_new(src: &Path, dest: &Path) -> Result<()> {
    let mut input = fs::File::open(src)?;
    let mut out = fs::File::create_new(dest)?;
    if let Err(error) = std::io::copy(&mut input, &mut out).and_then(|_| out.sync_all()) {
        drop(out);
        fs::remove_file(dest)?;
        return Err(error.into());
    }
    Ok(())
}

fn check_free(dir: &Path, name: &str) -> Result<()> {
    let base = name.strip_suffix(".disabled").unwrap_or(name);
    if dir.join(base).symlink_metadata().is_ok()
        || dir
            .join(format!("{base}.disabled"))
            .symlink_metadata()
            .is_ok()
    {
        return Err(validation("Ya existe en el destino."));
    }
    Ok(())
}

#[derive(serde::Deserialize, PartialEq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Enable,
    Disable,
    Copy,
    Remove,
}

fn change(
    dir: &Path,
    folder: &str,
    name: &str,
    action: Action,
    destination: Option<&Path>,
) -> Result<()> {
    validate_name(folder, name)?;
    let src = dir.join(name);
    if !src.symlink_metadata()?.is_file() {
        return Err(validation("Se esperaba un archivo normal."));
    }
    match action {
        Action::Copy => {
            let dest = destination.ok_or_else(|| validation("Falta el destino."))?;
            check_free(dest, name)?;
            copy_new(&src, &dest.join(name))?;
        }
        Action::Remove => fs::remove_file(src)?,
        Action::Enable | Action::Disable => {
            let base = name.strip_suffix(".disabled").unwrap_or(name);
            let target = if action == Action::Enable {
                dir.join(base)
            } else {
                dir.join(format!("{base}.disabled"))
            };
            if target != src {
                if target.symlink_metadata().is_ok() {
                    return Err(validation("Ya existe otra versión del archivo."));
                }
                fs::rename(src, target)?;
            }
        }
    }
    Ok(())
}

fn compatible(from: &Value, to: &Value, folder: &str) -> bool {
    from["mc_version"] == to["mc_version"]
        && (folder != "mods" || from["loader_name"] == to["loader_name"])
}

#[tauri::command(async)]
pub fn batch_content(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    folder: String,
    names: Vec<String>,
    action: Action,
    target: Option<String>,
) -> Result<Vec<String>> {
    if names.is_empty() || names.len() > 2000 {
        return Err(validation("Seleccioná entre 1 y 2000 archivos."));
    }
    let base = pathguard::app_base_dir(&app);
    idle(&state, &id)?;
    let (root, profile) = own(&base, &id)?;
    let dir = directory(&root, &folder)?;
    let dest = if action == Action::Copy {
        let other = target.ok_or_else(|| validation("Elegí otra instancia."))?;
        idle(&state, &other)?;
        let (path, p) = own(&base, &other)?;
        if other == id || !compatible(&profile, &p, &folder) {
            return Err(validation("Versión o cargador incompatibles."));
        }
        Some(directory(&path, &folder)?)
    } else {
        None
    };
    let mut errors = Vec::new();
    let mut mods = read_manifest(&root);
    let old_len = mods.len();
    for name in names {
        match change(&dir, &folder, &name, action, dest.as_deref()) {
            Err(e) => errors.push(format!("{name} — {e}")),
            Ok(()) if folder == "mods" && action == Action::Remove => {
                mods.retain(|m| m.filename != name.trim_end_matches(".disabled"))
            }
            Ok(()) => {}
        }
    }
    if old_len != mods.len() {
        write_manifest(&root, &mods)?;
    }
    Ok(errors)
}

fn validate_jar(path: &Path, loader: &str) -> Result<()> {
    if !path.symlink_metadata()?.is_file() || path.metadata()?.len() > MAX_JAR_BYTES {
        return Err(validation(
            "El JAR supera el límite o no es un archivo normal.",
        ));
    }
    let zip = lumineria_common::mrpack::open_pack(fs::File::open(path)?).map_err(validation)?;
    let descriptors: &[&str] = match loader.to_ascii_lowercase().as_str() {
        "forge" => &["META-INF/mods.toml", "mcmod.info"],
        "neoforge" => &["META-INF/neoforge.mods.toml", "META-INF/mods.toml"],
        "fabric" => &["fabric.mod.json"],
        "quilt" => &["fabric.mod.json", "quilt.mod.json"],
        _ => return Err(validation("Esta instancia no admite mods.")),
    };
    if !descriptors.iter().any(|d| zip.index_for_name(d).is_some()) {
        return Err(validation("El JAR no declara un mod para este cargador."));
    }
    Ok(())
}

#[tauri::command(async)]
pub fn import_jar(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<bool> {
    let Some(file) = app
        .dialog()
        .file()
        .add_filter("Mod de Minecraft", &["jar"])
        .blocking_pick_file()
    else {
        return Ok(false);
    };
    let src = file.into_path().map_err(|e| validation(e.to_string()))?;
    let name = src.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    validate_name("mods", name)?;
    if !name.ends_with(".jar") {
        return Err(validation("Elegí un JAR."));
    }
    idle(&state, &id)?;
    let (root, p) = own(&pathguard::app_base_dir(&app), &id)?;
    validate_jar(&src, p["loader_name"].as_str().unwrap_or_default())?;
    let dir = directory(&root, "mods")?;
    check_free(&dir, name)?;
    copy_new(&src, &dir.join(name))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copia_y_cambios_no_pisan_duplicados() {
        let root = tempfile::tempdir().unwrap();
        let a = directory(root.path(), "mods").unwrap();
        let b = directory(&root.path().join("otra"), "mods").unwrap();
        fs::write(a.join("a.jar"), b"original").unwrap();
        let run = |name, action| change(&a, "mods", name, action, Some(&b));
        run("a.jar", Action::Copy).unwrap();
        run("a.jar", Action::Disable).unwrap();
        assert!(run("a.jar.disabled", Action::Copy).is_err());
        assert!(run("../a.jar", Action::Remove).is_err());
        run("a.jar.disabled", Action::Enable).unwrap();
        run("a.jar", Action::Remove).unwrap();
        assert_eq!(fs::read(b.join("a.jar")).unwrap(), b"original");
    }
    #[test]
    fn protege_publicadas_e_incompatibles() {
        let root = tempfile::tempdir().unwrap();
        let a = serde_json::json!({"mc_version":"1.20","loader_name":"Forge","is_official":true});
        let b = serde_json::json!({"mc_version":"1.20","loader_name":"Fabric"});
        assert!(!compatible(&a, &b, "mods"));
        assert!(compatible(&a, &b, "shaderpacks"));
        fs::write(
            root.path().join("profiles.json"),
            serde_json::json!({"a":a}).to_string(),
        )
        .unwrap();
        assert!(own(root.path(), "a").is_err());
    }
    #[test]
    fn jar_segun_cargador() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        let mut zip = zip::ZipWriter::new(tmp.reopen().unwrap());
        zip.start_file(
            "META-INF/mods.toml",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.finish().unwrap();
        validate_jar(tmp.path(), "Forge").unwrap();
        assert!(validate_jar(tmp.path(), "Fabric").is_err());
    }
}
