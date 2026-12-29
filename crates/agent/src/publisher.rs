use crate::error::AgentError;
use crate::github::{self, Secret, Upload};
use crate::validation::{validate_remote_path, validate_ssh_host};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use tokio::fs;
use tokio::process::Command;

#[derive(Debug, Clone)]
pub enum PublishTarget {
    /// El agente corre en OTRA máquina: hay que salir por SSH (sigue usando rsync, es transferencia de red real).
    Ssh {
        ssh_host: String,
        remote_base: String,
        web_root: String,
    },
    /// El agente YA corre en el mismo servidor que sirve la web: todo es copia de archivos local, sin sudo ni scripts externos.
    LocalFs {
        base_path: PathBuf,
        web_root: PathBuf,
    },
    /// Igual que `LocalFs` (deja el sitio en `web_root`) y además lo sube a GitHub Pages,
    /// sin VPS ni puertos abiertos.
    Github {
        /// `usuario/repositorio`.
        repo: String,
        token: Secret,
        base_path: PathBuf,
        web_root: PathBuf,
    },
}

/// Valida los datos de un destino SSH antes de usarlos en `ssh`/`rsync` y en
/// el comando remoto.
pub fn validate_ssh_target(
    ssh_host: &str,
    remote_base: &str,
    web_root: &str,
) -> Result<(), AgentError> {
    validate_ssh_host(ssh_host)?;
    validate_remote_path(remote_base)?;
    validate_remote_path(web_root)
}

/// Entrecomilla una ruta ya validada con `validate_remote_path` para la shell
/// remota. `~/` queda fuera de las comillas para que la shell lo expanda.
fn sh_quote(path: &str) -> String {
    match path.strip_prefix("~/") {
        Some(rest) => format!("~/'{rest}'"),
        None => format!("'{path}'"),
    }
}

/// Las tres publican sobre la revisión `parent` y devuelven la nueva (solo GitHub).
pub async fn publish_packwiz(
    target: &PublishTarget,
    local_pack_dir: &Path,
    local_database_dir: &Path,
    pack_key: &str,
    parent: Option<&str>,
) -> Result<Option<String>> {
    // `pack_key` se usa como subdirectorio de `web_root` y de `base_path`, y en
    // ambos se hace `remove_dir_all`: no puede ser `..`, absoluto, etc.
    crate::validation::validate_server_id(pack_key).map_err(anyhow::Error::msg)?;
    match target {
        PublishTarget::Ssh {
            ssh_host,
            remote_base,
            web_root,
        } => {
            validate_ssh_target(ssh_host, remote_base, web_root).map_err(anyhow::Error::msg)?;
            tracing::info!("Publicando '{pack_key}' por SSH hacia {ssh_host}");
            let remote_pack = format!("{remote_base}/lumineria_packwiz/{pack_key}/");
            rsync(local_pack_dir, &remote_pack, Some(ssh_host)).await?;

            let remote_db = format!("{remote_base}/lumineria_database/");
            rsync(local_database_dir, &remote_db, Some(ssh_host)).await?;

            // En vez de depender de un publish.sh remoto, armamos el comando acá mismo.
            // Todas las rutas están validadas y pasan por `sh_quote`.
            let web = sh_quote(web_root);
            let web_images = sh_quote(&format!("{web_root}/images"));
            let web_pack = sh_quote(&format!("{web_root}/{pack_key}"));
            let db_json = sh_quote(&format!("{remote_base}/lumineria_database/modpacks.json"));
            let db_images = sh_quote(&format!("{remote_base}/lumineria_database/images/."));
            let src_pack = sh_quote(&format!("{remote_base}/lumineria_packwiz/{pack_key}"));
            let cmd = format!(
                "mkdir -p {web} {web_images} {web_pack} && \
                 cp {db_json} {web}/ && \
                 (cp -r {db_images} {web_images}/ 2>/dev/null || true) && \
                 rm -rf {web_pack} && \
                 cp -r {src_pack} {web_pack} && \
                 chmod -R 755 {web}"
            );
            run_remote(&cmd, ssh_host).await?;
        }
        PublishTarget::LocalFs {
            base_path,
            web_root,
        }
        | PublishTarget::Github {
            base_path,
            web_root,
            ..
        } => {
            tracing::info!("Publicando '{pack_key}' localmente (sin sudo, sin script externo)");

            // 1. Espejar el pack y la base de datos dentro de base_path (igual que hacía rsync --delete)
            let pack_dest = base_path.join("lumineria_packwiz").join(pack_key);
            mirror_dir(local_pack_dir, &pack_dest).await?;

            let db_dest = base_path.join("lumineria_database");
            mirror_dir(local_database_dir, &db_dest).await?;

            // 2. Publicar al web root
            fs::create_dir_all(web_root)
                .await
                .with_context(|| format!("no pude crear {}", web_root.display()))?;

            let db_json_src = db_dest.join("modpacks.json");
            if db_json_src.exists() {
                fs::copy(&db_json_src, web_root.join("modpacks.json"))
                    .await
                    .context("no pude copiar modpacks.json al web root")?;
            }

            let images_src = db_dest.join("images");
            if images_src.is_dir() {
                copy_dir_recursive(&images_src, &web_root.join("images")).await?;
            }

            let pack_web_dest = web_root.join(pack_key);
            if pack_web_dest.exists() {
                fs::remove_dir_all(&pack_web_dest).await.ok();
            }
            copy_dir_recursive(&pack_dest, &pack_web_dest).await?;

            set_permissions_recursive(web_root, 0o755).await.ok();

            if let PublishTarget::Github { repo, token, .. } = target {
                let upload = Upload {
                    message: &format!("Publicar {pack_key}"),
                    parent,
                    pack: Some(pack_key),
                    file: "modpacks.json",
                };
                return push_to_github(repo, token, web_root, &upload)
                    .await
                    .map(Some);
            }
        }
    }
    Ok(None)
}

/// Publica `studio.json` o `modpacks.json` y las imágenes, sin tocar los packs.
pub async fn publish_catalog(
    target: &PublishTarget,
    local_database_dir: &Path,
    file: &'static str,
    parent: Option<&str>,
) -> Result<Option<String>> {
    match target {
        PublishTarget::Ssh {
            ssh_host,
            remote_base,
            web_root,
        } => {
            validate_ssh_target(ssh_host, remote_base, web_root).map_err(anyhow::Error::msg)?;
            let remote_db = format!("{remote_base}/lumineria_database/");
            rsync(local_database_dir, &remote_db, Some(ssh_host)).await?;
            let web = sh_quote(web_root);
            let web_images = sh_quote(&format!("{web_root}/images"));
            let json = sh_quote(&format!("{remote_base}/lumineria_database/{file}"));
            let images = sh_quote(&format!("{remote_base}/lumineria_database/images/."));
            let cmd = format!(
                "mkdir -p {web} {web_images} && cp {json} {web}/ && \
                 (cp -r {images} {web_images}/ 2>/dev/null || true) && chmod -R 755 {web}"
            );
            run_remote(&cmd, ssh_host).await?;
        }
        PublishTarget::LocalFs { web_root, .. } | PublishTarget::Github { web_root, .. } => {
            fs::create_dir_all(web_root)
                .await
                .with_context(|| format!("no pude crear {}", web_root.display()))?;
            fs::copy(local_database_dir.join(file), web_root.join(file))
                .await
                .with_context(|| format!("no pude copiar {file} al web root"))?;
            let images = local_database_dir.join("images");
            if images.is_dir() {
                copy_dir_recursive(&images, &web_root.join("images")).await?;
            }
            set_permissions_recursive(web_root, 0o755).await.ok();
            if let PublishTarget::Github { repo, token, .. } = target {
                let upload = Upload {
                    message: &format!("Publicar {file}"),
                    parent,
                    pack: None,
                    file,
                };
                return push_to_github(repo, token, web_root, &upload)
                    .await
                    .map(Some);
            }
        }
    }
    Ok(None)
}

pub async fn unpublish_packwiz(
    target: &PublishTarget,
    local_database_dir: &Path,
    pack_key: &str,
    parent: Option<&str>,
) -> Result<Option<String>> {
    // `pack_key` se usa como subdirectorio de `web_root` y de `base_path`, y en
    // ambos se hace `remove_dir_all`: no puede ser `..`, absoluto, etc.
    crate::validation::validate_server_id(pack_key).map_err(anyhow::Error::msg)?;
    match target {
        PublishTarget::Ssh {
            ssh_host,
            remote_base,
            web_root,
        } => {
            validate_ssh_target(ssh_host, remote_base, web_root).map_err(anyhow::Error::msg)?;
            tracing::info!("Despublicando '{pack_key}' de {ssh_host}");
            let remote_db = format!("{remote_base}/lumineria_database/");
            rsync(local_database_dir, &remote_db, Some(ssh_host)).await?;

            let cmd = format!(
                "cp {} {}/ && rm -rf {} {}",
                sh_quote(&format!("{remote_base}/lumineria_database/modpacks.json")),
                sh_quote(web_root),
                sh_quote(&format!("{remote_base}/lumineria_packwiz/{pack_key}")),
                sh_quote(&format!("{web_root}/{pack_key}")),
            );
            run_remote(&cmd, ssh_host).await?;
        }
        PublishTarget::LocalFs {
            base_path,
            web_root,
        }
        | PublishTarget::Github {
            base_path,
            web_root,
            ..
        } => {
            tracing::info!("Despublicando '{pack_key}' localmente");
            let db_dest = base_path.join("lumineria_database");
            mirror_dir(local_database_dir, &db_dest).await?;

            let db_json_src = db_dest.join("modpacks.json");
            if db_json_src.exists() {
                fs::copy(&db_json_src, web_root.join("modpacks.json"))
                    .await
                    .context("no pude actualizar modpacks.json en el web root")?;
            }

            let pack_dest = base_path.join("lumineria_packwiz").join(pack_key);
            if pack_dest.exists() {
                fs::remove_dir_all(&pack_dest)
                    .await
                    .context("no pude borrar el pack de lumineria_packwiz")?;
            }
            let pack_web_dest = web_root.join(pack_key);
            if pack_web_dest.exists() {
                fs::remove_dir_all(&pack_web_dest)
                    .await
                    .context("no pude borrar el pack del web root")?;
            }

            if let PublishTarget::Github { repo, token, .. } = target {
                let upload = Upload {
                    message: &format!("Quitar {pack_key}"),
                    parent,
                    pack: Some(pack_key),
                    file: "modpacks.json",
                };
                return push_to_github(repo, token, web_root, &upload)
                    .await
                    .map(Some);
            }
        }
    }
    Ok(None)
}

/// Sube el sitio local a GitHub Pages y deja constancia en el log del agente.
async fn push_to_github(
    repo: &str,
    token: &Secret,
    web_root: &Path,
    upload: &Upload<'_>,
) -> Result<String> {
    let report = github::sync_dir(repo, token, web_root, upload)
        .await
        .context("no pude publicar en GitHub")?;
    tracing::info!(
        "GitHub {repo}: {} subidos, {} borrados, {} sin cambios{}",
        report.uploaded,
        report.deleted,
        report.unchanged,
        if report.committed {
            ""
        } else {
            " (nada que commitear)"
        }
    );
    Ok(report.head)
}

/// Copia recursiva simple (no sigue symlinks, suficiente para packs/mods/imágenes).
async fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst).await?;
    let mut entries = fs::read_dir(src).await?;
    while let Some(entry) = entries.next_entry().await? {
        let path = entry.path();
        let dest_path = dst.join(entry.file_name());
        if path.is_dir() {
            Box::pin(copy_dir_recursive(&path, &dest_path)).await?;
        } else {
            fs::copy(&path, &dest_path).await?;
        }
    }
    Ok(())
}

/// Equivalente a `rsync --delete`: borra el destino y lo recrea desde cero.
async fn mirror_dir(src: &Path, dst: &Path) -> Result<()> {
    if dst.exists() {
        fs::remove_dir_all(dst).await?;
    }
    copy_dir_recursive(src, dst).await
}

#[cfg(unix)]
async fn set_permissions_recursive(path: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut entries = fs::read_dir(path).await?;
    while let Some(entry) = entries.next_entry().await? {
        let p = entry.path();
        let perms = std::fs::Permissions::from_mode(mode);
        let _ = fs::set_permissions(&p, perms).await;
        if p.is_dir() {
            let _ = Box::pin(set_permissions_recursive(&p, mode)).await;
        }
    }
    Ok(())
}

#[cfg(not(unix))]
async fn set_permissions_recursive(_path: &Path, _mode: u32) -> Result<()> {
    Ok(())
}

async fn rsync(local: &Path, remote_path: &str, ssh_host: Option<&str>) -> Result<()> {
    let local_str = format!("{}/", local.display().to_string().trim_end_matches('/'));
    let dest = match ssh_host {
        Some(host) => format!("{host}:{remote_path}"),
        None => remote_path.to_string(),
    };
    let status = Command::new("rsync")
        .args(["-avz", "--delete", "--mkpath", "--", &local_str, &dest])
        .status()
        .await?;
    if !status.success() {
        bail!("rsync falló hacia {dest}");
    }
    Ok(())
}

async fn run_remote(cmd: &str, ssh_host: &str) -> Result<()> {
    let status = Command::new("ssh")
        .arg("--")
        .arg(ssh_host)
        .arg(cmd)
        .status()
        .await?;
    if !status.success() {
        bail!("comando remoto falló: {cmd}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_target_rejects_option_hosts_and_quoted_paths() {
        assert!(validate_ssh_target("-oProxyCommand=x", "~/lumineria", "/var/www/html").is_err());
        assert!(validate_ssh_target("vps", "/srv/it's", "/var/www/html").is_err());
        assert!(validate_ssh_target("vps", "~/lumineria", "/var/www/'x").is_err());
        assert!(validate_ssh_target("vps", "~/lumineria", "/var/www/html").is_ok());
    }

    #[test]
    fn sh_quote_keeps_tilde_expandable() {
        assert_eq!(sh_quote("~/lumineria/x"), "~/'lumineria/x'");
        assert_eq!(sh_quote("/var/www/html"), "'/var/www/html'");
    }
}
