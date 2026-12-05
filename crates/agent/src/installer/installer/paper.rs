//! PaperMC (Paper, Folia, Velocity): consulta de versiones e instalación.

use super::download::download_file;
use super::scripts::write_start_script;
use super::UA;
use anyhow::{bail, Result};
use protocol::ServerEvent;
use serde_json::Value;
use std::path::Path;
use tokio::sync::mpsc;

const PAPER_API_BASE: &str = "https://fill.papermc.io/v3/projects";

async fn fetch_best_build(
    client: &reqwest::Client,
    project: &str,
    mc_version: &str,
) -> Result<Value> {
    let version_url = format!("{}/{}/versions/{}", PAPER_API_BASE, project, mc_version);
    let builds_res = client
        .get(format!("{}/builds", version_url))
        .header("User-Agent", UA)
        .send()
        .await?;

    if !builds_res.status().is_success() {
        bail!("La versión {} no es válida para {}", mc_version, project);
    }

    let builds: Value = builds_res.json().await?;
    let arr = builds
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("Respuesta inválida de builds"))?;

    arr.iter()
        .find(|b| {
            let chan = b["channel"].as_str().unwrap_or("");
            chan == "STABLE" || chan == "RECOMMENDED"
        })
        .or_else(|| arr.first())
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("No hay compilaciones disponibles"))
}

pub async fn latest_papermc_build(
    client: &reqwest::Client,
    project: &str,
    mc_version: &str,
) -> Result<(String, String)> {
    let best_build = fetch_best_build(client, project, mc_version).await?;
    let jar_name = best_build["downloads"]["server:default"]["name"]
        .as_str()
        .unwrap_or("server.jar")
        .to_string();
    let build_number = best_build["id"]
        .as_u64()
        .map(|n| n.to_string())
        .unwrap_or_default();
    Ok((jar_name, build_number))
}

// Cada instalador recibe sus datos por separado; agruparlos en un struct obligaría
// a tocar todas las llamadas sin cambiar el comportamiento.
#[allow(clippy::too_many_arguments)]
pub async fn install_papermc(
    client: &reqwest::Client,
    project: &str,
    mc_version: &str,
    dest_dir: &Path,
    server_id: &str,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    min_ram: &str,
    max_ram: &str,
) -> Result<(String, String)> {
    // 👈 ahora devuelve (jar_name, build_number)
    let best_build = fetch_best_build(client, project, mc_version).await?;

    let jar_name = best_build["downloads"]["server:default"]["name"]
        .as_str()
        .unwrap_or("server.jar")
        .to_string();
    let build_number = best_build["id"]
        .as_u64()
        .map(|n| n.to_string())
        .unwrap_or_default();
    let download_url = best_build["downloads"]["server:default"]["url"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("No se encontró la url de descarga"))?;

    let output_path = dest_dir.join(&jar_name);
    download_file(
        download_url,
        &output_path,
        server_id,
        "Descargando Motor",
        tx,
    )
    .await?;
    write_start_script(dest_dir, project, min_ram, max_ram, &jar_name).await?;

    Ok((jar_name, build_number))
}

pub async fn latest_velocity_version(client: &reqwest::Client) -> Result<String> {
    let url = format!("{}/velocity", PAPER_API_BASE);
    let response = client.get(&url).header("User-Agent", UA).send().await?;
    if !response.status().is_success() {
        bail!(
            "HTTP {} al consultar versiones de Velocity",
            response.status()
        );
    }
    let json: Value = response.json().await?;
    let versions_obj = json["versions"]
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("Formato inesperado: falta 'versions'"))?;

    let mut candidates: Vec<String> = versions_obj
        .values()
        .filter_map(|v| v.as_array())
        .flatten()
        .filter_map(|v| v.as_str().map(|s| s.to_string()))
        .collect();

    candidates.sort_by_key(|v| version_sort_key(v));

    for version in candidates.into_iter().rev() {
        let builds_url = format!("{}/velocity/versions/{}/builds", PAPER_API_BASE, version);
        let Ok(res) = client
            .get(&builds_url)
            .header("User-Agent", UA)
            .send()
            .await
        else {
            continue;
        };
        if !res.status().is_success() {
            continue;
        }
        let Ok(builds): Result<Value, _> = res.json().await else {
            continue;
        };
        let has_good_build = builds
            .as_array()
            .map(|arr| {
                arr.iter()
                    .any(|b| matches!(b["channel"].as_str(), Some("STABLE") | Some("RECOMMENDED")))
            })
            .unwrap_or(false);
        if has_good_build {
            return Ok(version);
        }
    }
    bail!("No encontré ninguna versión de Velocity con build estable disponible")
}

fn version_sort_key(v: &str) -> Vec<u32> {
    v.split('-')
        .next()
        .unwrap_or(v)
        .split('.')
        .map(|p| p.parse::<u32>().unwrap_or(0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_sort_key_orders_numerically_not_lexically() {
        assert_eq!(version_sort_key("3.4.0"), vec![3, 4, 0]);
        assert!(version_sort_key("3.10.0") > version_sort_key("3.9.0"));
        assert!(version_sort_key("1.21.1") > version_sort_key("1.21"));
    }

    #[test]
    fn version_sort_key_ignores_suffix_and_garbage() {
        assert_eq!(version_sort_key("3.4.0-SNAPSHOT"), vec![3, 4, 0]);
        assert_eq!(version_sort_key("3.x.1"), vec![3, 0, 1]);
        assert_eq!(version_sort_key(""), vec![0]);
    }
}
