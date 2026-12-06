//! Valores iniciales que trae el pack (idioma, FOV…) y que se aplican UNA sola vez.
//!
//! El pack publica `lumineria-defaults/options.txt` con solo las claves que el estudio quiere
//! de partida. Tras la primera sincronización se mezclan en el `options.txt` de la instancia
//! (sin tocar el resto de claves) y se deja una marca: así el jugador puede cambiarlos después
//! y las actualizaciones no se los vuelven a pisar.

use crate::error::LauncherError;
use crate::pathguard;
use std::path::Path;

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
    let marker = instance_dir.join(MARKER);
    let source = instance_dir.join(DEFAULTS_FILE);
    if marker.exists() || !source.is_file() {
        return Ok(false);
    }
    if std::fs::metadata(&source)?.len() > MAX_BYTES {
        return Err(LauncherError::Validation(
            "El archivo de valores iniciales del pack es demasiado grande.".into(),
        ));
    }
    let defaults = std::fs::read_to_string(&source)?;
    let target = instance_dir.join("options.txt");
    let existing = std::fs::read_to_string(&target).unwrap_or_default();
    std::fs::write(&target, merge_options(&existing, &defaults))?;
    std::fs::write(marker, "ok")?;
    Ok(true)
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
    fn sin_archivo_en_el_pack_no_hace_nada() {
        assert!(!apply(Path::new("/no/existe/lumineria")).unwrap());
    }
}
