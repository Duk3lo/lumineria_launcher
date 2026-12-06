use crate::hashutil::{hash_bytes, verify_bytes};
use lumineria_common::packwiz::{IndexToml, ModMeta, PackToml};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Serialize, Clone)]
pub struct SyncedMod {
    pub name: String,
    pub filename: String,
    pub status: String,
}

fn base_url(pack_url: &str) -> String {
    match pack_url.rfind('/') {
        Some(idx) => pack_url[..=idx].to_string(),
        None => pack_url.to_string(),
    }
}

fn resolve_url(base: &str, relative: &str) -> String {
    format!("{}{}", base, relative)
}

enum UpdateReason {
    Missing,
    HashMismatch,
    SizeMismatch,
    UpToDate,
    Unverifiable,
}

async fn check_update_needed(
    dest_file: &Path,
    expected_hash: Option<&str>,
    hash_format: Option<&str>,
    download_url: &str,
    client: &reqwest::Client,
) -> UpdateReason {
    if !dest_file.exists() {
        return UpdateReason::Missing;
    }

    let local_bytes = match tokio::fs::read(dest_file).await {
        Ok(b) => b,
        Err(_) => return UpdateReason::Missing,
    };

    if let (Some(expected), Some(format)) = (expected_hash, hash_format) {
        if let Some(local_hash) = hash_bytes(&local_bytes, format) {
            return if local_hash.eq_ignore_ascii_case(expected) {
                UpdateReason::UpToDate
            } else {
                UpdateReason::HashMismatch
            };
        }
    }

    match client.head(download_url).send().await {
        Ok(resp) => match resp.content_length() {
            Some(remote_len) => {
                if remote_len as usize != local_bytes.len() {
                    UpdateReason::SizeMismatch
                } else {
                    UpdateReason::UpToDate
                }
            }
            None => UpdateReason::Unverifiable,
        },
        Err(_) => UpdateReason::Unverifiable,
    }
}

#[tauri::command]
pub async fn sync_packwiz_modpack(
    pack_url: String,
    instance_dir: String,
    force_shaders_enabled: bool,
) -> Result<Vec<SyncedMod>, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;

    let base = base_url(&pack_url);

    let pack_raw = client
        .get(&pack_url)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .text()
        .await
        .map_err(|e| e.to_string())?;
    let pack: PackToml =
        toml::from_str(&pack_raw).map_err(|e| format!("pack.toml inválido: {}", e))?;

    let index_url = resolve_url(&base, &pack.index.file);
    let index_raw = client
        .get(&index_url)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .text()
        .await
        .map_err(|e| e.to_string())?;

    let index: IndexToml =
        toml::from_str(&index_raw).map_err(|e| format!("index.toml inválido: {}", e))?;

    let mut results = Vec::new();

    for entry in index.files.iter().filter(|f| f.metafile) {
        let meta_url = resolve_url(&base, &entry.file);

        let meta_raw = match client.get(&meta_url).send().await {
            Ok(r) => r.text().await.unwrap_or_default(),
            Err(e) => {
                results.push(SyncedMod {
                    name: entry.file.clone(),
                    filename: entry.file.clone(),
                    status: format!("error: {}", e),
                });
                continue;
            }
        };

        let meta: ModMeta = match toml::from_str(&meta_raw) {
            Ok(m) => m,
            Err(e) => {
                results.push(SyncedMod {
                    name: entry.file.clone(),
                    filename: entry.file.clone(),
                    status: format!("error parseando: {}", e),
                });
                continue;
            }
        };

        if meta.side == "server" {
            results.push(SyncedMod {
                name: meta.name,
                filename: meta.filename,
                status: "omitido (server-only)".into(),
            });
            continue;
        }

        let download_url = match &meta.download.url {
            Some(u) => u.clone(),
            None => {
                results.push(SyncedMod {
                    name: meta.name,
                    filename: meta.filename,
                    status: "sin URL directa (curseforge no soportado aún)".into(),
                });
                continue;
            }
        };

        let category = entry.file.split('/').next().unwrap_or("mods");
        if category == ".." || category.contains('\\') {
            results.push(SyncedMod {
                name: entry.file.clone(),
                filename: entry.file.clone(),
                status: "ruta inválida en index.toml, omitido".into(),
            });
            continue;
        }
        let dest_dir = PathBuf::from(&instance_dir).join(category);
        tokio::fs::create_dir_all(&dest_dir)
            .await
            .map_err(|e| e.to_string())?;
        let dest_file = dest_dir.join(&meta.filename);

        let reason = check_update_needed(
            &dest_file,
            meta.download.hash.as_deref(),
            meta.download.hash_format.as_deref(),
            &download_url,
            &client,
        )
        .await;

        let (should_download, skip_status): (bool, Option<&str>) = match reason {
            UpdateReason::Missing | UpdateReason::HashMismatch | UpdateReason::SizeMismatch => {
                (true, None)
            }
            UpdateReason::UpToDate => (false, Some("ya presente (verificado)")),
            UpdateReason::Unverifiable => (false, Some("ya presente (sin verificar)")),
        };

        if !should_download {
            results.push(SyncedMod {
                name: meta.name,
                filename: meta.filename,
                status: skip_status.unwrap().into(),
            });
            continue;
        }

        let was_update = dest_file.exists();

        match client.get(&download_url).send().await {
            Ok(r) if r.status().is_success() => match r.bytes().await {
                Ok(bytes) => {
                    if let (Some(expected), Some(format)) = (
                        meta.download.hash.as_deref(),
                        meta.download.hash_format.as_deref(),
                    ) {
                        if let Err(e) = verify_bytes(&bytes, expected, format) {
                            results.push(SyncedMod {
                                name: meta.name,
                                filename: meta.filename,
                                status: format!("RECHAZADO: {e}"),
                            });
                            continue;
                        }
                    }

                    if let Err(e) = tokio::fs::write(&dest_file, &bytes).await {
                        results.push(SyncedMod {
                            name: meta.name,
                            filename: meta.filename,
                            status: format!("error guardando: {}", e),
                        });
                    } else {
                        results.push(SyncedMod {
                            name: meta.name,
                            filename: meta.filename,
                            status: if was_update {
                                "actualizado".into()
                            } else {
                                "descargado".into()
                            },
                        });
                    }
                }
                Err(e) => results.push(SyncedMod {
                    name: meta.name,
                    filename: meta.filename,
                    status: format!("error descargando: {}", e),
                }),
            },
            Ok(r) => results.push(SyncedMod {
                name: meta.name,
                filename: meta.filename,
                status: format!("HTTP {}", r.status()),
            }),
            Err(e) => results.push(SyncedMod {
                name: meta.name,
                filename: meta.filename,
                status: format!("error: {}", e),
            }),
        }
    }

    crate::games::minecraft::shaders::apply_shader_gpu_policy(
        Path::new(&instance_dir),
        force_shaders_enabled,
    )
    .await?;

    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_url_y_resolve_url() {
        assert_eq!(base_url("https://h/p/pack.toml"), "https://h/p/");
        assert_eq!(base_url("sin-barra"), "sin-barra");
        assert_eq!(
            resolve_url("https://h/p/", "mods/a.pw.toml"),
            "https://h/p/mods/a.pw.toml"
        );
    }

    #[tokio::test]
    async fn check_update_needed_compara_hash_local() {
        let dir = std::env::temp_dir().join(format!("lum_pw_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("m.jar");
        let client = reqwest::Client::new();

        let r = check_update_needed(&f, None, None, "http://127.0.0.1:1/x", &client).await;
        assert!(matches!(r, UpdateReason::Missing));

        std::fs::write(&f, b"hola").unwrap();
        let bueno = hash_bytes(b"hola", "sha256").unwrap();
        let r = check_update_needed(
            &f,
            Some(&bueno.to_uppercase()),
            Some("sha256"),
            "http://127.0.0.1:1/x",
            &client,
        )
        .await;
        assert!(matches!(r, UpdateReason::UpToDate));

        let r = check_update_needed(
            &f,
            Some("00"),
            Some("sha256"),
            "http://127.0.0.1:1/x",
            &client,
        )
        .await;
        assert!(matches!(r, UpdateReason::HashMismatch));

        let r = check_update_needed(&f, None, None, "http://127.0.0.1:1/x", &client).await;
        assert!(matches!(r, UpdateReason::Unverifiable));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
