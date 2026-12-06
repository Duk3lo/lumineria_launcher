//! Descarga de archivos con reintentos y progreso.

use super::UA;
use anyhow::{bail, Context, Result};
use protocol::ServerEvent;
use std::path::Path;
use tokio::fs;
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

pub async fn download_file(
    url: &str,
    dest: &Path,
    server_id: &str,
    step_name: &str,
    tx: &mpsc::UnboundedSender<ServerEvent>,
) -> Result<()> {
    const MAX_RETRIES: u32 = 5;

    // Si otro servidor ya bajó este mismo archivo, se reutiliza sin tocar la red.
    if super::cache::restore_download(url, dest).await {
        let _ = tx.send(ServerEvent::PackwizLog {
            id: server_id.to_string(),
            line: format!("Caché compartida: reutilizado «{step_name}»"),
        });
        let _ = tx.send(ServerEvent::InstallProgress {
            id: server_id.to_string(),
            step: step_name.to_string(),
            percentage: 100,
        });
        return Ok(());
    }

    let mut last_err: Option<anyhow::Error> = None;

    for attempt in 1..=MAX_RETRIES {
        let client = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(25))
            .timeout(std::time::Duration::from_secs(120))
            .local_address("0.0.0.0".parse::<std::net::IpAddr>().ok())
            .build()
            .context("no pude construir el cliente HTTP")?;

        match try_download_once(&client, url, dest, server_id, step_name, tx).await {
            Ok(()) => {
                super::cache::store_download(url, dest).await;
                return Ok(());
            }
            Err(e) => {
                let _ = tx.send(ServerEvent::PackwizLog {
                    id: server_id.to_string(),
                    line: format!(
                        "⚠️ Intento {attempt}/{MAX_RETRIES} falló descargando {url}: {e}"
                    ),
                });
                last_err = Some(e);
                if attempt < MAX_RETRIES {
                    tokio::time::sleep(std::time::Duration::from_secs(2 * attempt as u64)).await;
                }
            }
        }
    }

    let e = last_err.unwrap();
    let chain: Vec<String> = e.chain().map(|c| c.to_string()).collect();
    bail!(
        "No pude descargar {url} tras {MAX_RETRIES} intentos. Causa: {}",
        chain.join(" → ")
    );
}

async fn try_download_once(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    server_id: &str,
    step_name: &str,
    tx: &mpsc::UnboundedSender<ServerEvent>,
) -> Result<()> {
    let response = client
        .get(url)
        .header("User-Agent", UA)
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
        .context("error de red conectando al servidor de descarga")?;

    if !response.status().is_success() {
        bail!("Fallo HTTP: {}", response.status());
    }

    let mut tmp_name = dest.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".part");
    let tmp_dest = dest.with_file_name(tmp_name);

    let total_size = response.content_length().unwrap_or(0);
    let mut file = fs::File::create(&tmp_dest).await?;
    let mut stream = response.bytes_stream();
    let mut downloaded: u64 = 0;
    let mut last_percentage: Option<u8> = None;
    while let Some(item) = futures_util::StreamExt::next(&mut stream).await {
        let chunk = item.context("error leyendo datos durante la descarga")?;
        file.write_all(&chunk).await?;
        downloaded += chunk.len() as u64;
        if total_size > 0 {
            let percentage = ((downloaded as f32 / total_size as f32) * 100.0) as u8;
            if last_percentage.is_none_or(|p| percentage >= p + 5) || percentage == 100 {
                last_percentage = Some(percentage);
                let _ = tx.send(ServerEvent::InstallProgress {
                    id: server_id.to_string(),
                    step: step_name.to_string(),
                    percentage,
                });
            }
        }
    }
    file.flush().await?;
    drop(file);
    fs::rename(&tmp_dest, dest).await?;
    Ok(())
}
