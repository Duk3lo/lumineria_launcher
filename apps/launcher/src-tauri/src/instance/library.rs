use super::{batch, user_mods::validation};
use crate::{error::LauncherError, pathguard, AppState};
use serde_json::{json, Value};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

type Result<T> = std::result::Result<T, LauncherError>;

fn child(parent: &Path, name: &str) -> Result<PathBuf> {
    pathguard::validate_id(name).map_err(validation)?;
    let path = parent.join(name);
    match path.symlink_metadata() {
        Ok(meta) if meta.is_symlink() => Err(validation("No se permiten enlaces simbólicos.")),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(path),
    }
}

fn names(dir: &Path, extension: Option<&str>) -> Result<Vec<String>> {
    if !dir.try_exists()? {
        return Ok(vec![]);
    }
    let mut names = vec![];
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if pathguard::validate_id(&name).is_err() || name.starts_with('.') {
            continue;
        }
        if match extension {
            Some(ext) => kind.is_file() && name.ends_with(ext),
            None => kind.is_dir() && entry.path().join("level.dat").is_file(),
        } {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

fn copy_tree(src: &Path, dest: &Path, depth: u8) -> Result<()> {
    if depth > 64 {
        return Err(validation("Mundo con demasiadas subcarpetas."));
    }
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let target = dest.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            fs::create_dir(&target)?;
            copy_tree(&entry.path(), &target, depth + 1)?;
        } else if kind.is_file() {
            if entry.file_name() != "session.lock" {
                fs::copy(entry.path(), target)?;
            }
        } else {
            return Err(validation(
                "El mundo contiene enlaces o archivos especiales.",
            ));
        }
    }
    Ok(())
}

fn duplicate(src: &Path, dest: &Path, name: &str) -> Result<String> {
    if !child(src, "level.dat")?.is_file() {
        return Err(validation("Mundo sin level.dat."));
    }
    fs::create_dir_all(dest)?;
    let mut target_name = format!(
        "{}-{:08x}",
        name.chars().take(35).collect::<String>(),
        rand::random::<u32>()
    );
    if name.starts_with('.') {
        return Err(validation("Mundo oculto."));
    }
    while child(dest, &target_name)?.try_exists()? {
        target_name.push('1');
    }
    let temp = tempfile::tempdir_in(dest)?;
    copy_tree(src, temp.path(), 0)?;
    fs::rename(temp.path(), dest.join(&target_name))?;
    Ok(target_name)
}

#[derive(serde::Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Task {
    List,
    Backup { name: String },
    Restore { name: String },
    Screenshot { name: String },
    Packs { name: String },
    Toggle { name: String, pack: String },
}

#[tauri::command(async)]
pub fn instance_library(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    task: Task,
) -> Result<Value> {
    let base = pathguard::app_base_dir(&app);
    let (root, _) = batch::own(&base, &id)?;
    let saves = child(&root, "saves")?;
    let backup = child(&child(&base, "world-backups")?, &id)?;
    let photos = child(&root, "screenshots")?;
    if !matches!(
        task,
        Task::List | Task::Packs { .. } | Task::Screenshot { .. }
    ) {
        batch::idle(&state, &id)?;
    }
    match task {
        Task::List => Ok(
            json!({"worlds":names(&saves,None)?,"backups":names(&backup,None)?,"photos":names(&photos,Some(".png"))?}),
        ),
        Task::Backup { name } => Ok(json!(duplicate(&child(&saves, &name)?, &backup, &name)?)),
        Task::Restore { name } => Ok(json!(duplicate(&child(&backup, &name)?, &saves, &name)?)),
        Task::Screenshot { name } => {
            let path = child(&photos, &name)?;
            if !name.ends_with(".png")
                || !path.is_file()
                || path.metadata()?.len() > 32 * 1024 * 1024
            {
                return Err(validation("Captura inválida o mayor de 32 MiB."));
            }
            let img = image::ImageReader::with_format(
                std::io::BufReader::new(fs::File::open(path)?),
                image::ImageFormat::Png,
            )
            .decode()
            .map_err(|_| validation("Captura inválida."))?;
            let mut buffer = std::io::Cursor::new(Vec::new());
            img.thumbnail(1100, 650)
                .write_to(&mut buffer, image::ImageFormat::Png)
                .map_err(|_| validation("No se pudo crear la miniatura."))?;
            Ok(json!(buffer.into_inner()))
        }
        Task::Packs { name } => {
            let folder = child(&child(&saves, &name)?, "datapacks")?;
            let mut entries = names(&folder, Some(".zip"))?;
            entries.extend(names(&folder, Some(".zip.disabled"))?);
            Ok(json!(entries))
        }
        Task::Toggle { name, pack } => {
            let folder = child(&child(&saves, &name)?, "datapacks")?;
            let target = if let Some(n) = pack.strip_suffix(".zip.disabled") {
                format!("{n}.zip")
            } else if pack.ends_with(".zip") {
                format!("{pack}.disabled")
            } else {
                return Err(validation("Paquete inválido."));
            };
            let from = child(&folder, &pack)?;
            let to = child(&folder, &target)?;
            if !from.is_file() || to.try_exists()? {
                return Err(validation("No existe el paquete o ya hay otra copia."));
            }
            fs::rename(from, to)?;
            Ok(Value::Null)
        }
    }
}

#[tauri::command(async)]
pub fn add_datapack(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    name: String,
) -> Result<bool> {
    let Some(file) = app
        .dialog()
        .file()
        .add_filter("Paquete de datos", &["zip"])
        .blocking_pick_file()
    else {
        return Ok(false);
    };
    let path = file.into_path().map_err(|e| validation(e.to_string()))?;
    let (root, _) = batch::own(&pathguard::app_base_dir(&app), &id)?;
    batch::idle(&state, &id)?;
    let world = child(&child(&root, "saves")?, &name)?;
    if !child(&world, "level.dat")?.is_file() {
        return Err(validation("Seleccioná un mundo válido."));
    }
    let folder = child(&world, "datapacks")?;
    let filename = path
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| s.ends_with(".zip"))
        .ok_or_else(|| validation("Elegí un ZIP."))?;
    let target = child(&folder, filename)?;
    if child(&folder, &format!("{filename}.disabled"))?.try_exists()? {
        return Err(validation("El paquete ya está desactivado."));
    }
    fs::create_dir_all(&folder)?;
    let mut temp = tempfile::NamedTempFile::new_in(folder)?;
    let file = fs::File::open(path)?;
    let limit = 128 * 1024 * 1024;
    if std::io::copy(&mut file.take(limit + 1), &mut temp)? > limit {
        return Err(validation("Máximo 128 MiB."));
    }
    validate_datapack(temp.path())?;
    temp.persist_noclobber(target).map_err(|e| e.error)?;
    Ok(true)
}

fn validate_datapack(path: &Path) -> Result<()> {
    let mut zip = lumineria_common::mrpack::open_pack(fs::File::open(path)?).map_err(validation)?;
    let mut size = 0u64;
    for i in 0..zip.len() {
        let entry = zip.by_index(i).map_err(|_| validation("ZIP inválido."))?;
        size = size.saturating_add(entry.size());
        if entry.enclosed_name().is_none() || entry.is_symlink() || size > 512 * 1024 * 1024 {
            return Err(validation("Contenido de ZIP no permitido."));
        }
    }
    let file = zip
        .by_name("pack.mcmeta")
        .map_err(|_| validation("Falta pack.mcmeta en la raíz."))?;
    let meta: Value = serde_json::from_reader(file.take(65536))?;
    if !meta["pack"].is_object() {
        return Err(validation("pack.mcmeta inválido."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exige_metadatos_de_datapack_en_la_raiz() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prueba.zip");
        for (name, allowed) in [
            ("pack.mcmeta", true),
            ("carpeta/pack.mcmeta", false),
            ("../pack.mcmeta", false),
        ] {
            let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(br#"{"pack":{"pack_format":48,"description":"ejemplo"}}"#)
                .unwrap();
            zip.finish().unwrap();
            assert_eq!(validate_datapack(&path).is_ok(), allowed);
        }
    }

    #[test]
    fn copias_independientes_sin_sobrescribir() {
        let dir = tempfile::tempdir().unwrap();
        let world = dir.path().join("mundo");
        fs::create_dir(&world).unwrap();
        fs::write(world.join("level.dat"), "primero").unwrap();
        let backups = dir.path().join("copias");
        let copy = duplicate(&world, &backups, "mundo").unwrap();
        fs::write(world.join("level.dat"), "segundo").unwrap();
        let restored = duplicate(&backups.join(copy), dir.path(), "mundo").unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join(restored).join("level.dat")).unwrap(),
            "primero"
        );
        assert_eq!(
            fs::read_to_string(world.join("level.dat")).unwrap(),
            "segundo"
        );
        assert!(child(dir.path(), "../fuera").is_err());
    }
    #[cfg(unix)]
    #[test]
    fn rechaza_enlace() {
        let dir = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("/tmp", dir.path().join("saves")).unwrap();
        assert!(child(dir.path(), "saves").is_err());
    }
}
