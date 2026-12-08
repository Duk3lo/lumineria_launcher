//! Datapacks de Modrinth para Paper/Folia: van a `<mundo>/datapacks` del servidor.

use crate::api::state::AppState;
use crate::api::utils::{http_client, EnvFile};
use crate::validation;
use lumineria_common::{modrinth, mrpack};
use protocol::ServerEvent;
use std::path::Path;
use tokio::sync::mpsc;

const MAX_DATAPACK_BYTES: u64 = 512 * 1024 * 1024;

pub(crate) async fn add_datapack(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    project_id: String,
) {
    let tx = tx.clone();
    let server_dir = state.root.join(&id);
    tokio::spawn(async move {
        let event = match install(&server_dir, &project_id).await {
            Ok(name) => ServerEvent::Ack {
                ok: true,
                message: Some(format!(
                    "Datapack '{name}' guardado en el mundo. Se carga al reiniciar el servidor."
                )),
            },
            Err(message) => ServerEvent::Error { message },
        };
        let _ = tx.send(event);
    });
}

async fn install(server_dir: &Path, project_id: &str) -> Result<String, String> {
    validation::validate_modrinth_id(project_id).map_err(|e| e.to_string())?;
    let env_data = tokio::fs::read_to_string(server_dir.join("server.env"))
        .await
        .map_err(|e| format!("No pude leer la configuración del servidor: {e}"))?;
    let env = EnvFile::parse(&env_data);
    if !matches!(env.get("SERVER_TYPE"), Some("paper" | "folia")) {
        return Err("Los datapacks solo se instalan en servidores Paper o Folia.".into());
    }
    let mc_version = env.get("MC_VERSION").unwrap_or_default();
    let file = modrinth::resolve_latest(http_client(), project_id, mc_version, "datapack")
        .await?
        .ok_or_else(|| format!("No hay versión de ese datapack para Minecraft {mc_version}."))?
        .file;
    if !modrinth::is_trusted_download(&file.url) {
        return Err("La descarga no viene del CDN de Modrinth.".into());
    }
    validation::validate_zip_filename(&file.filename).map_err(|e| e.to_string())?;

    let level = crate::backups::level_name(server_dir).map_err(|e| e.to_string())?;
    let dir = server_dir.join(level).join("datapacks");
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| format!("No pude crear la carpeta de datapacks: {e}"))?;
    // Un enlace simbólico no puede sacar la escritura fuera del servidor.
    let inside = dir
        .canonicalize()
        .and_then(|d| Ok(d.starts_with(server_dir.canonicalize()?)))
        .map_err(|e| e.to_string())?;
    if !inside {
        return Err("La carpeta de datapacks apunta fuera del servidor.".into());
    }

    // Se descarga aparte: en el mundo solo entra un archivo con el hash correcto.
    let work = tempfile::tempdir_in(server_dir).map_err(|e| e.to_string())?;
    let partial = work.path().join("datapack.zip");
    mrpack::download_verified(
        http_client(),
        &file.url,
        &partial,
        (&file.sha1, &file.sha512),
        MAX_DATAPACK_BYTES,
    )
    .await?;
    tokio::fs::rename(&partial, dir.join(&file.filename))
        .await
        .map_err(|e| format!("No pude guardar el datapack: {e}"))?;
    Ok(file.filename)
}
