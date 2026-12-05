//! Sincronización de los mods del pack (packwiz) con el servidor.

use super::loaders::run_java;
use anyhow::{bail, Context, Result};
use protocol::ServerEvent;
use std::path::{Path, PathBuf};
use tokio::fs;
use tokio::sync::mpsc;

const PACKWIZ_INSTALLER_BOOTSTRAP_URL: &str = "https://github.com/packwiz/packwiz-installer-bootstrap/releases/download/v0.0.3/packwiz-installer-bootstrap.jar";

async fn ensure_installer_bootstrap(client: &reqwest::Client) -> Result<PathBuf> {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .context("no pude localizar la carpeta personal ($HOME)")?;
    let cache_dir = PathBuf::from(home).join(".cache").join("lumineria");
    fs::create_dir_all(&cache_dir).await?;
    let jar_path = cache_dir.join("packwiz-installer-bootstrap.jar");

    if jar_path.is_file() {
        return Ok(jar_path);
    }

    let bytes = client
        .get(PACKWIZ_INSTALLER_BOOTSTRAP_URL)
        .send()
        .await?
        .bytes()
        .await?;
    fs::write(&jar_path, &bytes).await?;
    Ok(jar_path)
}

pub async fn sync_server_mods(
    client: &reqwest::Client,
    pack_toml_url: &str,
    dest_dir: &Path,
    id: &str,
    tx: &mpsc::UnboundedSender<ServerEvent>,
) -> Result<()> {
    let bootstrap = ensure_installer_bootstrap(client).await?;
    crate::own_mods::stage_for_server(&dest_dir.join("packwiz"), dest_dir)
        .await
        .context("no pude copiar los mods propios al servidor")?;

    let _ = tx.send(ServerEvent::PackwizLog {
        id: id.to_string(),
        line: "> Descargando mods del servidor...".into(),
    });

    // El jar se copia al servidor para que lo vea igual un contenedor que un proceso.
    let bootstrap_in_server = dest_dir.join(".packwiz-bootstrap.jar");
    fs::copy(&bootstrap, &bootstrap_in_server)
        .await
        .context("no pude copiar packwiz-installer-bootstrap al servidor")?;
    let args = [
        "-jar".to_string(),
        ".packwiz-bootstrap.jar".into(),
        "-g".into(),
        "-s".into(),
        "server".into(),
        pack_toml_url.into(),
    ];
    let result = run_java(id, dest_dir, 21, &args).await;
    let _ = fs::remove_file(&bootstrap_in_server).await;
    let output = result.context("no pude ejecutar packwiz-installer")?;

    let joined: String = String::from_utf8_lossy(&output.stdout)
        .lines()
        .chain(String::from_utf8_lossy(&output.stderr).lines())
        .filter(|l| !l.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if !joined.is_empty() {
        let _ = tx.send(ServerEvent::PackwizLog {
            id: id.to_string(),
            line: joined,
        });
    }

    if !output.status.success() {
        bail!(
            "packwiz-installer-bootstrap terminó con error (código {:?})",
            output.status.code()
        );
    }

    Ok(())
}
