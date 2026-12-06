//! Instaladores de Fabric, Forge y NeoForge: ejecutan su instalador con Java.

use super::download::download_file;
use super::scripts::{write_start_script, write_start_script_run_sh};
use anyhow::{bail, Result};
use protocol::ServerEvent;
use std::path::Path;
use tokio::fs;
use tokio::sync::mpsc;

/// Argumentos del instalador de Fabric. El nombre del flag es `-mcversion` en minúsculas:
/// con `-mcVersion` el instalador lo ignora y descarga el Minecraft más reciente.
fn fabric_installer_args(mc_version: &str, loader_version: &str, max_ram: &str) -> Vec<String> {
    vec![
        format!("-Xmx{max_ram}"),
        "-jar".into(),
        "fabric-installer.jar".into(),
        "server".into(),
        "-mcversion".into(),
        mc_version.into(),
        "-loader".into(),
        loader_version.into(),
        "-downloadMinecraft".into(),
    ]
}

/// Versión de Minecraft que declara un `server.jar`, leída de su `version.json`.
fn jar_minecraft_version(jar: &Path) -> Option<String> {
    let file = std::fs::File::open(jar).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;
    let mut entry = archive.by_name("version.json").ok()?;
    let mut text = String::new();
    std::io::Read::read_to_string(&mut entry, &mut text).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    json["id"].as_str().map(str::to_string)
}

/// Falla si el `server.jar` instalado no es de la versión pedida, en lugar de dejar un
/// servidor que luego revienta al arrancar con un error de versión de Java.
async fn verify_minecraft_jar(dest_dir: &Path, mc_version: &str) -> Result<()> {
    let jar = dest_dir.join("server.jar");
    let found = tokio::task::spawn_blocking(move || jar_minecraft_version(&jar)).await?;
    match found {
        Some(v) if v != mc_version => bail!(
            "El instalador descargó Minecraft {v} en lugar de {mc_version}. Pulsa Reparar para reintentar."
        ),
        _ => Ok(()),
    }
}

// Cada instalador recibe sus datos por separado; agruparlos en un struct obligaría
// a tocar todas las llamadas sin cambiar el comportamiento.
#[allow(clippy::too_many_arguments)]
pub async fn install_fabric(
    client: &reqwest::Client,
    mc_version: &str,
    loader_version: &str,
    dest_dir: &Path,
    server_id: &str,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    min_ram: &str,
    max_ram: &str,
    java_major: u32,
) -> Result<()> {
    let response = client
        .get("https://meta.fabricmc.net/v2/versions/installer")
        .send()
        .await?;
    let installers: serde_json::Value = response.json().await?;
    let installer_ver = installers
        .as_array()
        .and_then(|arr| arr.iter().find(|i| i["stable"].as_bool() == Some(true)))
        .and_then(|i| i["version"].as_str())
        .unwrap_or("1.0.1");

    let installer_url = format!(
        "https://maven.fabricmc.net/net/fabricmc/fabric-installer/{0}/fabric-installer-{0}.jar",
        installer_ver
    );

    let installer_path = dest_dir.join("fabric-installer.jar");

    download_file(
        &installer_url,
        &installer_path,
        server_id,
        "Descargando Fabric Installer",
        tx,
    )
    .await?;

    let _ = tx.send(ServerEvent::InstallProgress {
        id: server_id.to_string(),
        step: "Ejecutando instalador de Fabric...".to_string(),
        percentage: 60,
    });

    let args = fabric_installer_args(mc_version, loader_version, max_ram);
    let reused = super::cache::seed_libraries(dest_dir).await;
    log_cache(tx, server_id, reused);
    let output = run_java(server_id, dest_dir, java_major, &args).await?;
    if !output.status.success() {
        bail!("Fallo en la ejecución de fabric-installer.");
    }
    super::cache::share_libraries(dest_dir).await;
    verify_minecraft_jar(dest_dir, mc_version).await?;

    let _ = fs::remove_file(installer_path).await;
    write_start_script(
        dest_dir,
        "fabric",
        min_ram,
        max_ram,
        "fabric-server-launch.jar",
    )
    .await?;
    Ok(())
}

// Cada instalador recibe sus datos por separado; agruparlos en un struct obligaría
// a tocar todas las llamadas sin cambiar el comportamiento.
#[allow(clippy::too_many_arguments)]
pub async fn install_mod_installer(
    url: &str,
    installer_name: &str,
    dest_dir: &Path,
    server_id: &str,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    min_ram: &str,
    max_ram: &str,
    java_major: u32,
) -> Result<()> {
    let installer_path = dest_dir.join(installer_name);
    download_file(
        url,
        &installer_path,
        server_id,
        "Descargando Instalador",
        tx,
    )
    .await?;

    let _ = tx.send(ServerEvent::InstallProgress {
        id: server_id.to_string(),
        step: "Extrayendo librerías... (Tomará un momento)".to_string(),
        percentage: 50,
    });

    let args = [
        "-Djava.net.preferIPv4Stack=true".to_string(), // evita el intento fallido a IPv6
        format!("-Xmx{max_ram}"),
        "-jar".into(),
        installer_name.into(),
        "--installServer".into(),
    ];

    let reused = super::cache::seed_libraries(dest_dir).await;
    log_cache(tx, server_id, reused);

    const MAX_RETRIES: u32 = 3;
    let mut last_joined = String::new();
    let mut last_code: Option<i32> = None;
    let mut success = false;

    for attempt in 1..=MAX_RETRIES {
        if attempt > 1 {
            let _ = tx.send(ServerEvent::PackwizLog {
                id: server_id.to_string(),
                line: format!(
                    "🔁 Reintentando instalación del cargador (intento {attempt}/{MAX_RETRIES})..."
                ),
            });
        }

        let output = run_java(server_id, dest_dir, java_major, &args).await?;

        let joined: String = String::from_utf8_lossy(&output.stdout)
            .lines()
            .chain(String::from_utf8_lossy(&output.stderr).lines())
            .filter(|l| !l.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n");

        if output.status.success() {
            if !joined.is_empty() {
                let _ = tx.send(ServerEvent::PackwizLog {
                    id: server_id.to_string(),
                    line: joined,
                });
            }
            success = true;
            break;
        }

        last_joined = joined;
        last_code = output.status.code();

        if attempt < MAX_RETRIES {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
    }

    if !success {
        if !last_joined.is_empty() {
            let _ = tx.send(ServerEvent::PackwizLog {
                id: server_id.to_string(),
                line: last_joined,
            });
        }
        bail!(
            "Fallo en la instalación del cargador de mods tras {MAX_RETRIES} intentos (código {:?}). Mirá el log de arriba.",
            last_code
        );
    }

    super::cache::share_libraries(dest_dir).await;
    let _ = fs::remove_file(installer_path).await;
    if dest_dir.join("run.sh").exists() {
        write_start_script_run_sh(dest_dir).await?;
    } else {
        let jar = find_launch_jar(dest_dir).await?;
        write_start_script(dest_dir, "forge", min_ram, max_ram, &jar).await?;
    }
    Ok(())
}

fn log_cache(tx: &mpsc::UnboundedSender<ServerEvent>, server_id: &str, reused: usize) {
    if reused > 0 {
        let _ = tx.send(ServerEvent::PackwizLog {
            id: server_id.to_string(),
            line: format!("Reutilizando {reused} librerías de la caché compartida"),
        });
    }
}

/// Ejecuta `java <args>` en `dest_dir` con el runtime del servidor.
pub(super) async fn run_java(
    server_id: &str,
    dest_dir: &Path,
    java_major: u32,
    args: &[String],
) -> Result<std::process::Output> {
    use crate::runtime::{self, JavaJob, ServerRuntime};
    let job = JavaJob {
        dir: dest_dir,
        java_major,
        args,
    };
    Ok(runtime::for_server(server_id).await?.run_java(&job).await?)
}

async fn find_launch_jar(dest_dir: &Path) -> Result<String> {
    let mut entries = fs::read_dir(dest_dir).await?;
    let mut best: Option<String> = None;
    while let Some(entry) = entries.next_entry().await? {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.ends_with(".jar") && !name.to_lowercase().contains("installer") {
            best = Some(name);
        }
    }
    best.ok_or_else(|| anyhow::anyhow!("No encontré un jar ejecutable tras la instalación"))
}

#[cfg(test)]
mod tests {
    use super::fabric_installer_args;

    #[test]
    fn fabric_recibe_la_version_con_el_flag_en_minusculas() {
        let args = fabric_installer_args("1.21.1", "0.20.1", "4G");
        let pos = args
            .iter()
            .position(|a| a == "-mcversion")
            .expect("flag -mcversion");
        assert_eq!(args[pos + 1], "1.21.1");
        assert!(!args.iter().any(|a| a == "-mcVersion"));
    }
}
