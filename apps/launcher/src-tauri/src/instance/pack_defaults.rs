//! Valores iniciales que trae el pack (idioma, FOV…) y que se aplican UNA sola vez.
//!
//! El pack publica `lumineria-defaults/options.txt` con solo las claves que el estudio quiere
//! de partida. Tras la primera sincronización se mezclan en el `options.txt` de la instancia
//! (sin tocar el resto de claves) y se deja una marca: así el jugador puede cambiarlos después
//! y las actualizaciones no se los vuelven a pisar.

use crate::error::LauncherError;
use crate::pathguard;
use std::path::Path;

#[cfg(test)]
const DEFAULTS_FILE: &str = "lumineria-defaults/options.txt";
const MARKER: &str = ".lumineria_defaults_aplicados";
const MAX_BYTES: u64 = 64 * 1024;

/// Mezcla `defaults` sobre `existing` (formato `clave:valor` por línea): las claves del pack
/// sustituyen a las que ya había y las demás se conservan tal cual.
pub fn merge_options(existing: &str, defaults: &str) -> String {
    let wanted: Vec<(&str, &str)> = defaults
        .lines()
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim(), v.trim()))
        .filter(|(k, _)| !k.is_empty())
        .collect();
    let mut used = vec![false; wanted.len()];
    let mut out: Vec<String> = existing
        .lines()
        .map(|line| {
            let key = line.split_once(':').map(|(k, _)| k.trim());
            match key.and_then(|k| wanted.iter().position(|(wk, _)| *wk == k)) {
                Some(i) => {
                    used[i] = true;
                    format!("{}:{}", wanted[i].0, wanted[i].1)
                }
                None => line.to_string(),
            }
        })
        .collect();
    for (i, (k, v)) in wanted.iter().enumerate() {
        if !used[i] {
            out.push(format!("{k}:{v}"));
        }
    }
    out.join("\n") + "\n"
}

/// Aplica los valores iniciales si el pack los trae y aún no se aplicaron. Devuelve `true` si lo hizo.
pub fn apply(instance_dir: &Path) -> Result<bool, LauncherError> {
    use std::fs;
    let tree = instance_dir.join("lumineria-defaults");
    if !tree.try_exists()? || !tree.symlink_metadata()?.is_dir() {
        return Ok(false);
    }
    let marker = instance_dir.join(MARKER);
    let tree_marker = instance_dir.join(".lumineria_archivos_iniciales");
    if tree_marker.try_exists()? {
        return Ok(false);
    }
    let mut pending = vec![std::path::PathBuf::new()];
    let mut changed = false;
    let mut count = 0;
    let mut remaining = lumineria_common::mrpack::MAX_OVERRIDE_BYTES;
    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(tree.join(&folder))? {
            let entry = entry?;
            count += 1;
            if count > lumineria_common::mrpack::MAX_ZIP_ENTRIES {
                return Err(LauncherError::Validation(
                    "Demasiados archivos iniciales.".into(),
                ));
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.starts_with('.') || lumineria_common::mrpack::safe_relative(name).is_err() {
                continue;
            }
            let rel = folder.join(name);
            let target = instance_dir.join(&rel);
            let kind = entry.file_type()?;
            if kind.is_dir() {
                if folder.as_os_str().is_empty()
                    && !["config", "resourcepacks", "shaderpacks"].contains(&name)
                {
                    continue;
                }
                match fs::symlink_metadata(&target) {
                    Ok(meta) if !meta.is_dir() => continue,
                    Ok(_) => (),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => fs::create_dir(&target)?,
                    Err(e) => return Err(e.into()),
                }
                pending.push(rel);
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let options = rel == Path::new("options.txt");
            let existing = match fs::symlink_metadata(&target) {
                Ok(meta) if options && meta.is_file() => true,
                Ok(_) => continue,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
                Err(e) => return Err(e.into()),
            };
            let ext = rel
                .extension()
                .and_then(|v| v.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let allowed = if rel.starts_with("shaderpacks") || rel.starts_with("resourcepacks") {
                ext == "zip"
            } else {
                [
                    "txt",
                    "cfg",
                    "json",
                    "json5",
                    "toml",
                    "properties",
                    "yml",
                    "yaml",
                    "conf",
                    "ini",
                    "snbt",
                ]
                .contains(&ext.as_str())
            };
            if !allowed {
                continue;
            }
            let mut tmp = tempfile::NamedTempFile::new_in(target.parent().unwrap_or(instance_dir))?;
            if options {
                if marker.try_exists()? {
                    continue;
                }
                if entry.metadata()?.len() > MAX_BYTES {
                    return Err(LauncherError::Validation(
                        "options.txt supera los 64 KiB.".into(),
                    ));
                }
                let previous = if existing {
                    fs::read_to_string(&target)?
                } else {
                    String::new()
                };
                use std::io::Write;
                tmp.write_all(
                    merge_options(&previous, &fs::read_to_string(entry.path())?).as_bytes(),
                )?;
                tmp.persist(&target).map_err(|e| e.error)?;
                fs::File::create_new(&marker)?;
            } else {
                lumineria_common::mrpack::copy_limited(
                    &mut fs::File::open(entry.path())?,
                    &mut tmp,
                    &mut remaining,
                )
                .map_err(LauncherError::Validation)?;
                tmp.persist_noclobber(&target).map_err(|e| e.error)?;
            }
            changed = true;
        }
    }
    fs::File::create_new(tree_marker)?;
    Ok(changed)
}

#[tauri::command]
pub fn apply_pack_defaults(
    app: tauri::AppHandle,
    instance_dir: String,
) -> Result<bool, LauncherError> {
    let dir = pathguard::ensure_within_str(&instance_dir, &pathguard::allowed_roots(&app))
        .map_err(LauncherError::Validation)?;
    apply(&dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sustituye_solo_las_claves_del_pack_y_conserva_el_resto() {
        let out = merge_options("fov:0.5\nguiScale:2\nlang:en_us\n", "lang:es_es\nfov:1.0\n");
        assert_eq!(out, "fov:1.0\nguiScale:2\nlang:es_es\n");
    }

    #[test]
    fn anade_las_claves_que_faltan() {
        assert_eq!(merge_options("", "lang:es_es\n"), "lang:es_es\n");
        assert_eq!(
            merge_options("guiScale:2\n", "lang:es_es"),
            "guiScale:2\nlang:es_es\n"
        );
    }

    #[test]
    fn se_aplica_una_sola_vez() {
        let dir = std::env::temp_dir().join(format!("lum-def-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("lumineria-defaults")).unwrap();
        std::fs::write(dir.join(DEFAULTS_FILE), "lang:es_es\n").unwrap();
        std::fs::write(dir.join("options.txt"), "guiScale:3\n").unwrap();
        assert!(apply(&dir).unwrap());
        // El jugador cambia el idioma: la siguiente vez no se le pisa.
        std::fs::write(dir.join("options.txt"), "lang:en_us\n").unwrap();
        assert!(!apply(&dir).unwrap());
        assert_eq!(
            std::fs::read_to_string(dir.join("options.txt")).unwrap(),
            "lang:en_us\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn instala_el_arbol_una_vez_y_respeta_archivos_personales() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for name in [
            "config/estudio/color.json",
            "config/local.toml",
            "shaderpacks/luz.zip",
            "avisos.txt",
        ] {
            let path = root.join("lumineria-defaults").join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"pack").unwrap();
        }
        std::fs::create_dir(root.join("config")).unwrap();
        std::fs::write(root.join("config/local.toml"), b"personal").unwrap();
        assert!(apply(root).unwrap());
        for name in [
            "config/estudio/color.json",
            "shaderpacks/luz.zip",
            "avisos.txt",
        ] {
            assert_eq!(std::fs::read(root.join(name)).unwrap(), b"pack");
        }
        assert_eq!(
            std::fs::read(root.join("config/local.toml")).unwrap(),
            b"personal"
        );
        std::fs::remove_file(root.join("avisos.txt")).unwrap();
        assert!(!apply(root).unwrap());
        assert!(!root.join("avisos.txt").exists());
    }

    #[test]
    fn sin_archivo_en_el_pack_no_hace_nada() {
        assert!(!apply(Path::new("/no/existe/lumineria")).unwrap());
    }
}
