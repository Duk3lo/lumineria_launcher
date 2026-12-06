//! `.jar` arrastrados desde el explorador del sistema al pack. Solo se leen
//! rutas que llegaron en el evento nativo de arrastre: el frontend no puede
//! pedir la lectura de una ruta cualquiera.

use crate::core::state::AppState;
use crate::error::ManagerError;
use std::path::{Path, PathBuf};

/// Evento que el manager emite al frontend con las rutas soltadas.
pub const DROP_EVENT: &str = "jars-dropped";
/// `[activo, x, y]` (píxeles físicos) mientras se arrastra algo encima de la ventana.
pub const HOVER_EVENT: &str = "drop-hover";
/// `[x, y]` del cursor en el momento de soltar.
pub const DROP_AT_EVENT: &str = "drop-at";
/// Tope por archivo: sobra para cualquier mod y viaja en base64 por el WebSocket.
pub const MAX_JAR_BYTES: u64 = 256 * 1024 * 1024;
/// Tope de un archivo de configuración (json, txt, toml…).
pub const MAX_CONFIG_BYTES: u64 = 1024 * 1024;
/// Extensiones de configuración que se pueden arrastrar al pack además de los `.jar`.
const CONFIG_EXTENSIONS: [&str; 11] = [
    "json",
    "json5",
    "txt",
    "toml",
    "properties",
    "yml",
    "yaml",
    "cfg",
    "conf",
    "ini",
    "snbt",
];

/// Tope de tamaño según el tipo de archivo; `None` si no se admite arrastrarlo.
pub fn limit_for(name: &str) -> Option<u64> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    if ext == "jar" || ext == "zip" {
        Some(MAX_JAR_BYTES)
    } else if CONFIG_EXTENSIONS.contains(&ext.as_str()) {
        Some(MAX_CONFIG_BYTES)
    } else {
        None
    }
}

/// Lee un archivo arrastrado (`.jar` o configuración) respetando el tope de su tipo.
pub async fn read_dropped(path: &Path) -> Result<(String, Vec<u8>), ManagerError> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| ManagerError::InvalidInput("nombre de archivo no válido".into()))?;
    let limit = limit_for(name).ok_or_else(|| {
        ManagerError::InvalidInput(format!(
            "'{name}' no se puede subir arrastrando (solo .jar, .zip y archivos de configuración)"
        ))
    })?;
    read_regular(path, limit).await
}

fn lock(state: &AppState) -> std::sync::MutexGuard<'_, Vec<PathBuf>> {
    state.dropped_jars.lock().unwrap_or_else(|e| e.into_inner())
}

/// Guarda las rutas del último arrastre, sustituyendo las anteriores.
pub fn remember_drop(state: &AppState, paths: &[PathBuf]) {
    *lock(state) = paths.to_vec();
}

/// Consume las rutas pedidas. Si alguna no llegó en un arrastre, falla y no
/// consume ninguna.
pub fn take_dropped(state: &AppState, requested: &[String]) -> Result<Vec<PathBuf>, ManagerError> {
    let wanted: Vec<PathBuf> = requested.iter().map(PathBuf::from).collect();
    let mut dropped = lock(state);
    if let Some(missing) = wanted.iter().find(|path| !dropped.contains(path)) {
        return Err(ManagerError::InvalidInput(format!(
            "'{}' no llegó de un arrastre al manager; suelta los archivos de nuevo",
            missing.display()
        )));
    }
    dropped.retain(|path| !wanted.contains(path));
    Ok(wanted)
}

/// Lee un archivo normal (ni carpeta ni enlace simbólico) por debajo de `max_bytes`.
/// Devuelve el nombre del archivo y su contenido.
async fn read_regular(path: &Path, max_bytes: u64) -> Result<(String, Vec<u8>), ManagerError> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| ManagerError::InvalidInput("nombre de archivo no válido".into()))?
        .to_string();
    let meta = tokio::fs::symlink_metadata(path).await?;
    if !meta.is_file() {
        return Err(ManagerError::InvalidInput(format!(
            "'{name}' no es un archivo normal"
        )));
    }
    let too_big = || {
        ManagerError::InvalidInput(format!(
            "'{name}' pesa más de {} MB",
            max_bytes / (1024 * 1024)
        ))
    };
    if meta.len() > max_bytes {
        return Err(too_big());
    }
    let bytes = tokio::fs::read(path).await?;
    if bytes.len() as u64 > max_bytes {
        return Err(too_big());
    }
    Ok((name, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> AppState {
        AppState {
            connection: tokio::sync::Mutex::new(None),
            local_agent: tokio::sync::Mutex::new(None),
            dropped_jars: std::sync::Mutex::new(Vec::new()),
        }
    }

    #[test]
    fn only_paths_from_the_last_drop_can_be_taken() {
        let state = state();
        remember_drop(
            &state,
            &[PathBuf::from("/x/a.jar"), PathBuf::from("/x/b.jar")],
        );
        assert!(take_dropped(&state, &["/x/c.jar".to_string()]).is_err());
        // Un fallo no consume nada.
        let taken = take_dropped(&state, &["/x/a.jar".to_string()]).unwrap();
        assert_eq!(taken, vec![PathBuf::from("/x/a.jar")]);
        assert!(take_dropped(&state, &["/x/a.jar".to_string()]).is_err());
        assert!(take_dropped(&state, &["/x/b.jar".to_string()]).is_ok());
    }

    #[tokio::test]
    async fn reads_a_regular_jar_and_refuses_the_rest() {
        let tmp = tempfile::tempdir().unwrap();
        let jar = tmp.path().join("Mod-1.0.JAR");
        std::fs::write(&jar, b"contenido").unwrap();
        let (name, bytes) = read_regular(&jar, 1024).await.unwrap();
        assert_eq!(name, "Mod-1.0.JAR");
        assert_eq!(bytes, b"contenido");

        let folder = tmp.path().join("carpeta.jar");
        std::fs::create_dir(&folder).unwrap();
        assert!(read_regular(&folder, 1024).await.is_err());

        assert!(read_regular(&jar, 3).await.is_err(), "tope por tamaño");
        assert!(read_regular(&tmp.path().join("no-existe.jar"), 1024)
            .await
            .is_err());
    }

    #[test]
    fn dropped_types_and_limits() {
        assert_eq!(limit_for("mod.JAR"), Some(MAX_JAR_BYTES));
        assert_eq!(limit_for("options.txt"), Some(MAX_CONFIG_BYTES));
        assert_eq!(limit_for("config.json"), Some(MAX_CONFIG_BYTES));
        assert_eq!(limit_for("virus.exe"), None);
        assert_eq!(limit_for("sin-extension"), None);
    }

    #[tokio::test]
    async fn reads_config_but_refuses_other_types() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("options.txt");
        std::fs::write(&cfg, b"lang:es_es").unwrap();
        assert_eq!(read_dropped(&cfg).await.unwrap().1, b"lang:es_es");
        let exe = tmp.path().join("x.exe");
        std::fs::write(&exe, b"x").unwrap();
        assert!(read_dropped(&exe).await.is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn symlinked_jar_is_not_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("real.jar");
        std::fs::write(&target, b"secreto").unwrap();
        let link = tmp.path().join("enlace.jar");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(read_regular(&link, 1024).await.is_err());
    }
}
