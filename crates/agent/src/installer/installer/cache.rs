//! Caché compartida entre servidores, como la carpeta de assets del launcher.
//!
//! Vive en `<root>/.cache` (los ids de servidor no pueden empezar por punto, así que no se
//! confunde con uno). Hay dos partes:
//! - `downloads/`: archivos descargados por URL (instaladores, jars de Paper...). Las URLs de
//!   versiones concretas son inmutables, así que se reutilizan tal cual; se copian al servidor.
//! - `libraries/`: librerías que dejan los instaladores de Forge/NeoForge/Fabric. Se enlazan
//!   (hard link) al servidor nuevo antes de instalar, y el instalador salta lo que ya está.

use sha2::{Digest, Sha256};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

static CACHE_DIR: OnceLock<PathBuf> = OnceLock::new();
static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Activa la caché en `dir`. Sin llamarla (p. ej. en tests) todo se descarga siempre.
pub fn init(dir: PathBuf) {
    let _ = CACHE_DIR.set(dir);
}

fn downloads_path(url: &str) -> Option<PathBuf> {
    let dir = CACHE_DIR.get()?;
    let digest = Sha256::digest(url.as_bytes());
    let key: String = digest.iter().take(12).map(|b| format!("{b:02x}")).collect();
    let name = url
        .rsplit('/')
        .next()
        .unwrap_or("file")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect::<String>();
    Some(dir.join("downloads").join(format!("{key}-{name}")))
}

fn unique_tmp(path: &Path) -> PathBuf {
    let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".tmp-{}-{n}", std::process::id()));
    path.with_file_name(name)
}

/// Copia el archivo cacheado de `url` a `dest`. `true` si había uno válido.
pub(super) async fn restore_download(url: &str, dest: &Path) -> bool {
    let Some(cached) = downloads_path(url) else {
        return false;
    };
    match tokio::fs::metadata(&cached).await {
        Ok(meta) if meta.is_file() && meta.len() > 0 => {}
        _ => return false,
    }
    let _ = tokio::fs::remove_file(dest).await;
    tokio::fs::copy(&cached, dest).await.is_ok()
}

/// Guarda `dest` (ya descargado entero) en la caché de `url`. Es best-effort.
pub(super) async fn store_download(url: &str, dest: &Path) {
    let Some(cached) = downloads_path(url) else {
        return;
    };
    let Some(parent) = cached.parent() else {
        return;
    };
    if tokio::fs::create_dir_all(parent).await.is_err() {
        return;
    }
    // Se copia a un temporal y se renombra: dos instalaciones a la vez nunca ven un archivo a medias.
    let tmp = unique_tmp(&cached);
    if tokio::fs::copy(dest, &tmp).await.is_ok() {
        if tokio::fs::rename(&tmp, &cached).await.is_err() {
            let _ = tokio::fs::remove_file(&tmp).await;
        }
    } else {
        let _ = tokio::fs::remove_file(&tmp).await;
    }
}

fn libraries_cache() -> Option<PathBuf> {
    CACHE_DIR.get().map(|dir| dir.join("libraries"))
}

/// Enlaza a `dest_dir/libraries` las librerías ya cacheadas. Devuelve cuántas.
pub(super) async fn seed_libraries(dest_dir: &Path) -> usize {
    let Some(cache) = libraries_cache() else {
        return 0;
    };
    mirror_missing(cache, dest_dir.join("libraries")).await
}

/// Añade a la caché las librerías que dejó el instalador en `dest_dir/libraries`.
pub(super) async fn share_libraries(dest_dir: &Path) -> usize {
    let Some(cache) = libraries_cache() else {
        return 0;
    };
    mirror_missing(dest_dir.join("libraries"), cache).await
}

async fn mirror_missing(from: PathBuf, to: PathBuf) -> usize {
    tokio::task::spawn_blocking(move || mirror_tree(&from, &to).unwrap_or(0))
        .await
        .unwrap_or(0)
}

/// Replica en `to` lo que falte de `from`: hard link y, si no se puede, copia.
fn mirror_tree(from: &Path, to: &Path) -> io::Result<usize> {
    if !from.is_dir() {
        return Ok(0);
    }
    let mut count = 0;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let src = entry.path();
        let dst = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            count += mirror_tree(&src, &dst)?;
        } else if kind.is_file() && !dst.exists() {
            std::fs::create_dir_all(to)?;
            // Se enlaza a un temporal y se renombra para no dejar archivos a medias.
            let tmp = unique_tmp(&dst);
            let linked =
                std::fs::hard_link(&src, &tmp).or_else(|_| std::fs::copy(&src, &tmp).map(|_| ()));
            if linked.is_ok() && std::fs::rename(&tmp, &dst).is_ok() {
                count += 1;
            } else {
                let _ = std::fs::remove_file(&tmp);
            }
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirror_links_only_missing_files_recursively() {
        let tmp = tempfile::tempdir().unwrap();
        let from = tmp.path().join("from");
        let to = tmp.path().join("to");
        std::fs::create_dir_all(from.join("a/b")).unwrap();
        std::fs::write(from.join("a/b/x.jar"), b"nuevo").unwrap();
        std::fs::write(from.join("y.jar"), b"y").unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(to.join("y.jar"), b"existente").unwrap();

        let n = mirror_tree(&from, &to).unwrap();

        assert_eq!(n, 1);
        assert_eq!(std::fs::read(to.join("a/b/x.jar")).unwrap(), b"nuevo");
        assert_eq!(std::fs::read(to.join("y.jar")).unwrap(), b"existente");
        assert_eq!(mirror_tree(&from, &to).unwrap(), 0);
    }

    #[test]
    fn missing_source_is_not_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(
            mirror_tree(&tmp.path().join("nope"), tmp.path()).unwrap(),
            0
        );
    }
}
