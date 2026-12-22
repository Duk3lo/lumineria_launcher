use futures_util::StreamExt;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tauri::Emitter;
use tokio::time::{sleep, Duration};

use crate::hashutil::verify_bytes;
use crate::net;

/// Carpeta de assets común a todas las instancias (`<base>/assets` cuando la
/// instancia está en `<base>/instances/<id>`), para no bajarlos dos veces.
pub fn assets_dir(instance_dir: &Path) -> PathBuf {
    instance_dir
        .parent()
        .filter(|p| p.file_name().is_some_and(|n| n == "instances"))
        .and_then(Path::parent)
        .unwrap_or(instance_dir)
        .join("assets")
}

/// Pasa a la carpeta común los assets que una instancia ya había descargado.
/// Lo que no se pueda mover se queda donde está y se vuelve a descargar.
fn move_into(from: &Path, to: &Path) {
    let Ok(entries) = std::fs::read_dir(from) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        if kind.is_dir() {
            move_into(&source, &target);
        } else if kind.is_file() {
            if target.exists() {
                let _ = std::fs::remove_file(&source);
            } else if std::fs::create_dir_all(to).is_ok() {
                let _ = std::fs::rename(&source, &target);
            }
        }
    }
    // Solo borra la carpeta si quedó vacía.
    let _ = std::fs::remove_dir(from);
}

async fn adopt_instance_assets(instance_dir: &Path, shared: &Path) {
    let own = instance_dir.join("assets");
    if own == shared || !own.is_dir() {
        return;
    }
    let shared = shared.to_path_buf();
    let _ = tokio::task::spawn_blocking(move || {
        for sub in ["indexes", "objects"] {
            move_into(&own.join(sub), &shared.join(sub));
        }
    })
    .await;
}

pub async fn ensure_assets(
    window: Option<&tauri::Window>,
    instance_dir: &Path,
    version_json: &Value,
    cancel: &Arc<std::sync::atomic::AtomicBool>,
) -> Result<(), String> {
    let asset_id = version_json["assetIndex"]["id"]
        .as_str()
        .unwrap_or("legacy");
    let asset_url = version_json["assetIndex"]["url"].as_str();

    let assets = assets_dir(instance_dir);
    adopt_instance_assets(instance_dir, &assets).await;
    let indexes_dir = assets.join("indexes");
    tokio::fs::create_dir_all(&indexes_dir)
        .await
        .map_err(|e| e.to_string())?;
    let index_path = indexes_dir.join(format!("{}.json", asset_id));

    let index_json: Value = if index_path.exists() {
        let content = tokio::fs::read_to_string(&index_path)
            .await
            .map_err(|e| e.to_string())?;
        serde_json::from_str(&content).map_err(|e| format!("JSON del índice corrupto: {}", e))?
    } else {
        let url =
            asset_url.ok_or("No se encontró la URL del assetIndex en el JSON de la versión")?;
        let resp = net::download_client()
            .get(url)
            .send()
            .await
            .map_err(|e| format!("Sin conexión al descargar el índice de assets: {}", e))?;
        let raw = resp.text().await.map_err(|e| e.to_string())?;
        let index = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        write_atomic(&index_path, raw.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        index
    };
    let objects_dir = assets.join("objects");
    let objects = index_json["objects"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut pending = Vec::new();

    for meta in objects.values() {
        if let Some(hash) = meta["hash"].as_str() {
            if hash.len() != 40 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("Hash de recurso inválido.".into());
            }
            let dest = objects_dir.join(&hash[0..2]).join(hash);
            if !dest.exists() {
                pending.push(hash.to_string());
            }
        }
    }

    let total = pending.len();
    if total == 0 {
        return Ok(());
    }
    let done = Arc::new(AtomicUsize::new(0));
    let objects_dir_shared = Arc::new(objects_dir);
    let cancel_shared = cancel.clone();

    let results: Vec<Result<(), String>> = futures_util::stream::iter(pending)
        .map(|hash| {
            let client = net::download_client().clone();
            let objects_dir = objects_dir_shared.clone();
            let done = done.clone();
            let window = window.cloned();
            let cancel = cancel_shared.clone();

            async move {
                let prefix = &hash[0..2];
                let dest_dir = objects_dir.join(prefix);
                tokio::fs::create_dir_all(&dest_dir)
                    .await
                    .map_err(|e| e.to_string())?;
                let dest_file = dest_dir.join(&hash);

                let url = format!(
                    "https://resources.download.minecraft.net/{}/{}",
                    prefix, hash
                );

                let mut success = false;
                let mut last_error = String::new();

                for attempt in 0..8 {
                    if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                        return Err("Cancelado por el usuario".to_string());
                    }
                    match client.get(&url).send().await {
                        Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                            Ok(bytes) => match verify_bytes(&bytes, &hash, "sha1") {
                                Ok(()) => {
                                    if write_atomic(&dest_file, &bytes).await.is_ok() {
                                        success = true;
                                        break;
                                    } else {
                                        last_error = "no se pudo escribir a disco".into();
                                    }
                                }
                                Err(e) => last_error = e,
                            },
                            Err(e) => last_error = format!("error leyendo respuesta: {}", e),
                        },
                        Ok(resp) => last_error = format!("HTTP {}", resp.status()),
                        Err(e) => last_error = e.to_string(),
                    }
                    let backoff = (1u64 << attempt.min(4)).min(20);
                    sleep(Duration::from_secs(backoff)).await;
                }

                if !success {
                    return Err(format!("Error descargando asset {}: {}", hash, last_error));
                }

                let n = done.fetch_add(1, Ordering::SeqCst) + 1;
                if let Some(window) = window {
                    let _ = window.emit(
                        "assets-progress",
                        serde_json::json!({ "done": n, "total": total }),
                    );
                }
                Ok::<(), String>(())
            }
        })
        .buffer_unordered(16)
        .collect()
        .await;

    let failed: Vec<String> = results.into_iter().filter_map(|r| r.err()).collect();

    if failed.iter().any(|e| e == "Cancelado por el usuario") {
        return Err("Cancelado por el usuario".to_string());
    }
    if !failed.is_empty() {
        return Err(format!(
            "No se pudieron descargar {} de {} assets. Ejemplo: {}",
            failed.len(),
            total,
            failed[0]
        ));
    }

    Ok(())
}

/// Escribe en un temporal y lo renombra: nadie ve un asset a medio escribir.
pub(super) async fn write_atomic(dest: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let part = dest.with_extension(format!("{}.part", NEXT.fetch_add(1, Ordering::Relaxed)));
    tokio::fs::write(&part, bytes).await?;
    tokio::fs::rename(&part, dest).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instances_share_one_assets_dir() {
        let a = assets_dir(Path::new("/base/instances/a"));
        assert_eq!(a, Path::new("/base/assets"));
        assert_eq!(a, assets_dir(Path::new("/base/instances/b")));
        assert_eq!(
            assets_dir(Path::new("/otra/carpeta")),
            Path::new("/otra/carpeta/assets")
        );
    }

    #[tokio::test]
    async fn existing_instance_assets_are_moved_not_redownloaded() {
        let base = tempfile::tempdir().unwrap();
        let instance = base.path().join("instances").join("a");
        let object = instance.join("assets/objects/ab/abcd");
        std::fs::create_dir_all(object.parent().unwrap()).unwrap();
        std::fs::write(&object, "x").unwrap();

        let shared = assets_dir(&instance);
        adopt_instance_assets(&instance, &shared).await;

        assert!(shared.join("objects/ab/abcd").is_file());
        assert!(!instance.join("assets/objects").exists());
    }
}
