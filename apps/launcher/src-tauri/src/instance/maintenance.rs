//! Conserva una copia verificada del contenido administrado para reparar sin red.
//! Los mundos, ajustes personales y archivos ajenos al inventario nunca se eliminan.
use super::{batch, modpack, user_mods::validation};
use crate::{error::LauncherError, pathguard, AppState};
use lumineria_common::{moddeps, mrpack};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::Mutex,
};
use tauri::{AppHandle, State};

const CURRENT: &str = ".lumineria-pack";
const PREVIOUS: &str = ".lumineria-previous";
type Result<T> = std::result::Result<T, LauncherError>;

#[derive(Default, Serialize, Deserialize, PartialEq)]
struct Inventory {
    version: String,
    source: String,
    files: BTreeMap<String, String>,
}

fn hash(path: &Path) -> Result<String> {
    let mut input = fs::File::open(path)?;
    if input.metadata()?.len() > mrpack::MAX_FILE_BYTES {
        return Err(validation("Archivo demasiado grande para verificar."));
    }
    let mut digest = Sha512::new();
    let mut chunk = [0; 65536];
    loop {
        let n = input.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        digest.update(&chunk[..n]);
    }
    Ok(hex::encode(digest.finalize()))
}

fn managed(name: &str) -> bool {
    let base = name.strip_suffix(".disabled").unwrap_or(name);
    base.starts_with("mods/") && base.ends_with(".jar")
        || (base.starts_with("resourcepacks/") || base.starts_with("shaderpacks/"))
            && base.ends_with(".zip")
        || mrpack::server_config(name)
        || name == "descargas-curseforge.txt"
}

fn checked(root: &Path, name: &str) -> Result<PathBuf> {
    let rel = mrpack::safe_relative(name).map_err(validation)?;
    let mut path = root.to_owned();
    for part in rel.components() {
        path.push(part);
        if path.symlink_metadata().is_ok_and(|m| m.is_symlink()) {
            return Err(validation(
                "No se admiten enlaces en el contenido administrado.",
            ));
        }
    }
    Ok(path)
}

pub(super) fn record(root: &Path, source: &Path, version: &str) -> Result<()> {
    let cache = root.join(CURRENT);
    fs::create_dir(&cache)?;
    let mut index = Inventory {
        version: version.into(),
        source: hash(source)?,
        ..Default::default()
    };
    let mut folders = vec![String::new()];
    while let Some(prefix) = folders.pop() {
        for entry in fs::read_dir(root.join(&prefix))? {
            let entry = entry?;
            let rel = format!("{prefix}{}", entry.file_name().to_string_lossy());
            if entry.file_type()?.is_dir() {
                if !prefix.is_empty()
                    || matches!(
                        rel.as_str(),
                        "mods" | "shaderpacks" | "resourcepacks" | "config"
                    )
                {
                    folders.push(format!("{rel}/"));
                }
            } else if managed(&rel) && entry.file_type()?.is_file() {
                let dest = checked(&cache, &rel)?;
                fs::create_dir_all(dest.parent().unwrap())?;
                fs::copy(entry.path(), &dest)?;
                index.files.insert(rel, hash(&dest)?);
            }
        }
    }
    fs::write(cache.join("inventory.json"), serde_json::to_vec(&index)?)?;
    Ok(())
}

fn read(cache: &Path) -> Result<Inventory> {
    let path = checked(cache, "inventory.json")?;
    if cache.symlink_metadata()?.is_symlink() || path.metadata()?.len() > 32 * 1024 * 1024 {
        return Err(validation("Inventario inválido."));
    }
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

#[derive(Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Repair,
    Local,
    Remote,
    Rollback,
}

#[derive(Debug, PartialEq)]
struct Change {
    rel: String,
    before: Option<String>,
    after: Option<String>,
}
#[derive(Debug, PartialEq, Default)]
struct Plan {
    changes: Vec<Change>,
    conflicts: Vec<String>,
}

fn compare(root: &Path, old: &Inventory, new: &Inventory, repair: bool) -> Result<Plan> {
    let mut plan = Plan::default();
    for rel in old
        .files
        .keys()
        .chain(new.files.keys())
        .collect::<BTreeSet<_>>()
    {
        if !managed(rel) {
            return Err(validation("Ruta ajena al pack."));
        }
        let live = checked(root, rel)?;
        let before = if live.try_exists()? {
            Some(hash(&live)?)
        } else {
            None
        };
        let after = new.files.get(rel).cloned();
        if before == after {
            continue;
        }
        let disabled = if let Some(base) = rel.strip_suffix(".disabled") {
            base.to_string()
        } else {
            format!("{rel}.disabled")
        };
        let modified = before.is_some() && before.as_ref() != old.files.get(rel);
        if (before.is_none() && checked(root, &disabled)?.try_exists()?)
            || (modified && (!repair || rel.starts_with("config/")))
        {
            plan.conflicts.push(rel.clone());
            continue;
        }
        plan.changes.push(Change {
            rel: rel.clone(),
            before,
            after,
        });
    }
    Ok(plan)
}

fn describe(
    plan: &Plan,
    old: &Inventory,
    new: &Inventory,
    cache: &Path,
    loader: &str,
) -> Result<String> {
    let mut lines = vec![format!(
        "{} → {}",
        if old.version.is_empty() {
            "Sin inventario"
        } else {
            &old.version
        },
        new.version
    )];
    let mut jars = Vec::new();
    for rel in new
        .files
        .keys()
        .filter(|p| p.starts_with("mods/") && p.ends_with(".jar"))
    {
        if let Some(info) = moddeps::inspect_jar(
            std::io::BufReader::new(fs::File::open(checked(cache, rel)?)?),
            Some(loader),
        ) {
            jars.push(info);
        }
    }
    for slug in moddeps::missing_dependencies(&jars).keys() {
        lines.push(format!("Dependencia pendiente · {slug}"));
    }
    for change in &plan.changes {
        let verb = if change.before.is_none() {
            "Añadir"
        } else if change.after.is_none() {
            "Quitar"
        } else {
            "Reemplazar"
        };
        lines.push(format!("{verb} · {}", change.rel));
    }
    for rel in &plan.conflicts {
        lines.push(format!("Conservar cambio local · {rel}"));
    }
    if plan.changes.is_empty() {
        lines.push("Sin cambios en los archivos del juego.".into());
    }
    Ok(lines.join("\n"))
}

struct Preview {
    id: String,
    mode: Mode,
    work: tempfile::TempDir,
    plan: Plan,
    old: Inventory,
    new: Inventory,
}

static PREVIEW: Mutex<Option<Preview>> = Mutex::new(None);

fn compatible(profile: &serde_json::Value, info: &mrpack::PackInfo) -> bool {
    let loader = profile["loader_name"].as_str().unwrap_or("vanilla");
    let v = profile["loader_version"].as_str().unwrap_or("");
    let v = v
        .strip_prefix(&format!("{}-", info.mc_version))
        .unwrap_or(v);
    profile["mc_version"] == info.mc_version
        && loader.eq_ignore_ascii_case(&info.loader)
        && info.loader_version.as_deref().is_none_or(|required| {
            v == required || (info.loader == "forge" && v.starts_with(&format!("{required}-")))
        })
}

#[tauri::command]
pub async fn maintain_pack(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    mode: Mode,
    invitation: Option<String>,
) -> Result<String> {
    batch::idle(&state, &id)?;
    let (root, profile) = batch::own(&pathguard::app_base_dir(&app), &id)?;
    fs::create_dir_all(&root)?;
    let work = tempfile::tempdir_in(&root)?;
    let current = checked(&root, CURRENT)?;
    let old = if current.try_exists()? {
        read(&current)?
    } else {
        Inventory::default()
    };
    let candidate = work.path().join("instance");
    let cache = match mode {
        Mode::Repair | Mode::Rollback => {
            let name = if mode == Mode::Repair {
                CURRENT
            } else {
                PREVIOUS
            };
            let cache = checked(&root, name)?;
            if !cache.try_exists()? {
                return Err(validation(
                    "No hay copia verificada. Elegí el archivo original con «Desde archivo».",
                ));
            }
            cache
        }
        Mode::Remote | Mode::Local => {
            let project =
                if mode == Mode::Remote {
                    Some(profile["modrinth_project_id"].as_str().ok_or_else(|| {
                        validation("Esta instancia no está vinculada a Modrinth.")
                    })?)
                } else {
                    None
                };
            let (info, version) =
                modpack::prepare(&app, &id, project, work.path(), false, invitation).await?;
            if !compatible(&profile, &info) {
                return Err(validation("Cambia la versión de Minecraft o el cargador. Importá el pack en una instancia nueva."));
            }
            record(&candidate, &work.path().join("pack.mrpack"), &version)?;
            candidate.join(CURRENT)
        }
    };
    let new = read(&cache)?;
    let plan = compare(&root, &old, &new, mode == Mode::Repair)?;
    let message = describe(&plan, &old, &new, &cache, &new_loader(&profile))?;
    let mut guard = PREVIEW
        .lock()
        .map_err(|_| validation("No se pudo preparar la vista previa."))?;
    *guard = Some(Preview {
        id,
        mode,
        work,
        plan,
        old,
        new,
    });
    Ok(message)
}

fn new_loader(p: &serde_json::Value) -> String {
    p["loader_name"]
        .as_str()
        .unwrap_or("vanilla")
        .to_ascii_lowercase()
}

fn move_file(from: &Path, to: &Path, moved: &mut Vec<(PathBuf, PathBuf)>) -> Result<()> {
    if to.symlink_metadata().is_ok() {
        return Err(validation("El destino cambió durante la operación."));
    }
    fs::create_dir_all(to.parent().unwrap())?;
    fs::rename(from, to)?;
    moved.push((from.into(), to.into()));
    Ok(())
}

fn apply(root: &Path, preview: Preview) -> Result<usize> {
    let Preview {
        mode,
        work,
        plan,
        old,
        new,
        ..
    } = preview;
    let current = checked(root, CURRENT)?;
    let previous = checked(root, PREVIOUS)?;
    let cache = match mode {
        Mode::Repair => current.clone(),
        Mode::Rollback => previous.clone(),
        _ => work.path().join("instance").join(CURRENT),
    };
    let staged = work.path().join("ready");
    let backup = work.path().join("backup");
    if compare(root, &old, &new, mode == Mode::Repair)? != plan {
        return Err(validation(
            "La instancia cambió. Revisá de nuevo la vista previa.",
        ));
    }
    for change in &plan.changes {
        if let Some(expected) = &change.after {
            let target = checked(&staged, &change.rel)?;
            fs::create_dir_all(target.parent().unwrap())?;
            fs::copy(checked(&cache, &change.rel)?, &target)?;
            if hash(&target)? != *expected {
                return Err(validation(
                    "Copia dañada. Volvé a elegir el archivo original.",
                ));
            }
        }
    }
    let mut moved = vec![];
    let result = (|| -> Result<()> {
        for change in &plan.changes {
            let live = checked(root, &change.rel)?;
            if change.before.is_some() {
                move_file(&live, &backup.join(&change.rel), &mut moved)?;
            }
            if change.after.is_some() {
                move_file(&staged.join(&change.rel), &live, &mut moved)?;
            }
        }
        if mode != Mode::Repair && old != new {
            let incoming = work.path().join("incoming");
            move_file(&cache, &incoming, &mut moved)?;
            if previous.try_exists()? {
                move_file(&previous, &work.path().join("discard"), &mut moved)?;
            }
            if current.try_exists()? {
                move_file(&current, &previous, &mut moved)?;
            }
            move_file(&incoming, &current, &mut moved)?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        for (from, to) in moved.into_iter().rev() {
            if fs::rename(to, from).is_err() {
                let saved = work.keep();
                return Err(validation(format!(
                    "No se completó la recuperación. Respaldo en {}",
                    saved.display()
                )));
            }
        }
        return Err(error);
    }
    Ok(plan.changes.len())
}

#[tauri::command(async)]
pub fn finish_pack(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    accept: bool,
) -> Result<usize> {
    let preview = PREVIEW
        .lock()
        .map_err(|_| validation("Vista previa no disponible."))?
        .take()
        .filter(|p| p.id == id)
        .ok_or_else(|| validation("Repetí la comprobación de la instancia."))?;
    if !accept {
        return Ok(0);
    }
    batch::idle(&state, &id)?;
    let (root, _) = batch::own(&pathguard::app_base_dir(&app), &id)?;
    apply(&root, preview)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(root: &Path, version: &str) {
        fs::create_dir_all(root.join("mods")).unwrap();
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(root.join("mods/base.jar"), version).unwrap();
        fs::write(root.join("config/base.toml"), version).unwrap();
        record(root, &root.join("mods/base.jar"), version).unwrap();
    }

    fn preview(root: &Path, mode: Mode) -> Preview {
        let work = tempfile::tempdir_in(root).unwrap();
        let cache = match mode {
            Mode::Local | Mode::Remote => {
                let folder = work.path().join("instance");
                fixture(&folder, "v2");
                folder.join(CURRENT)
            }
            Mode::Repair => root.join(CURRENT),
            Mode::Rollback => root.join(PREVIOUS),
        };
        let old = read(&root.join(CURRENT)).unwrap();
        let new = read(&cache).unwrap();
        let plan = compare(root, &old, &new, mode == Mode::Repair).unwrap();
        Preview {
            id: "demo".into(),
            mode,
            work,
            plan,
            old,
            new,
        }
    }

    #[test]
    fn actualiza_y_revierte_sin_tocar_ajustes_ni_mods_locales() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fixture(root, "v1");
        fs::write(root.join("mods/local.jar"), "local").unwrap();
        fs::write(root.join("config/base.toml"), "personal").unwrap();
        let pending = preview(root, Mode::Local);
        assert_eq!(pending.plan.conflicts, ["config/base.toml"]);
        assert_eq!(apply(root, pending).unwrap(), 1);
        assert_eq!(fs::read(root.join("mods/base.jar")).unwrap(), b"v2");
        assert_eq!(apply(root, preview(root, Mode::Local)).unwrap(), 0);
        apply(root, preview(root, Mode::Rollback)).unwrap();
        assert_eq!(fs::read(root.join("mods/base.jar")).unwrap(), b"v1");
        assert_eq!(
            fs::read(root.join("config/base.toml")).unwrap(),
            b"personal"
        );
        assert_eq!(fs::read(root.join("mods/local.jar")).unwrap(), b"local");
    }

    #[test]
    fn reparacion_respeta_deshabilitados_y_detecta_copia_corrupta() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fixture(root, "v1");
        let path = root.join("mods/base.jar");
        let disabled = root.join("mods/base.jar.disabled");
        fs::rename(&path, &disabled).unwrap();
        assert!(preview(root, Mode::Repair).plan.changes.is_empty());
        fs::remove_file(disabled).unwrap();
        apply(root, preview(root, Mode::Repair)).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"v1");
        fs::write(&path, "dañado").unwrap();
        fs::write(root.join(CURRENT).join("mods/base.jar"), b"roto").unwrap();
        assert!(apply(root, preview(root, Mode::Repair)).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "dañado");
    }

    #[test]
    fn fallo_de_escritura_revierte_y_cancelar_no_modifica() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fixture(root, "v1");
        drop(preview(root, Mode::Local));
        let pending = preview(root, Mode::Local);
        fs::create_dir(pending.work.path().join("incoming")).unwrap();
        assert!(apply(root, pending).is_err());
        assert_eq!(fs::read(root.join("config/base.toml")).unwrap(), b"v1");
        assert_eq!(fs::read(root.join("mods/base.jar")).unwrap(), b"v1");
        assert_eq!(read(&root.join(CURRENT)).unwrap().version, "v1");
    }

    #[test]
    fn detecta_cambios_despues_de_la_vista_previa() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fixture(root, "v1");
        let pending = preview(root, Mode::Local);
        fs::write(root.join("mods/base.jar"), "local").unwrap();
        assert!(apply(root, pending).is_err());
        assert_eq!(fs::read(root.join("mods/base.jar")).unwrap(), b"local");
    }
}
