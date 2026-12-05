use crate::api::state::AppState;
use crate::runtime::{self, ServerRuntime};
use protocol::ServerEvent;
use std::collections::HashMap;
use tokio::fs;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

pub(crate) async fn recreate_container(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
) {
    let tx_clone = tx.clone();
    let root_clone = state.root.clone();
    tokio::spawn(async move {
        let dest_dir = root_clone.join(&id);
        let env_path = dest_dir.join("server.env");

        let env_data = match fs::read_to_string(&env_path).await {
            Ok(d) => d,
            Err(_) => {
                let _ = tx_clone.send(ServerEvent::Error {
                    message: "No encontré la configuración.".into(),
                });
                return;
            }
        };

        let mut server_type = "paper".to_string();
        let mut mc_version = "latest".to_string();

        for line in env_data.lines() {
            if line.starts_with("SERVER_TYPE=") {
                server_type = line
                    .split('=')
                    .nth(1)
                    .unwrap_or("paper")
                    .replace('"', "")
                    .trim()
                    .to_string();
            }
            if line.starts_with("MC_VERSION=") {
                mc_version = line
                    .split('=')
                    .nth(1)
                    .unwrap_or("latest")
                    .replace('"', "")
                    .trim()
                    .to_string();
            }
        }

        if !dest_dir.join("start.sh").exists() {
            let _ = tx_clone.send(ServerEvent::Error {
                message: "Falta start.sh — reinstala el motor antes de recrear.".into(),
            });
            return;
        }

        match runtime::prepare(&id, &dest_dir, &server_type, &mc_version).await {
            Ok(()) => {
                let _ = tx_clone.send(ServerEvent::Ack {
                    ok: true,
                    message: Some("Contenedor recreado".into()),
                });
            }
            Err(e) => {
                let _ = tx_clone.send(e.to_event("Error: "));
            }
        }
    });
}

pub(crate) async fn delete_server(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    log_tasks: &mut HashMap<String, JoinHandle<()>>,
    id: String,
) {
    if let Some(handle) = log_tasks.remove(&id) {
        handle.abort();
    }

    let tx_clone = tx.clone();
    let root_clone = state.root.clone();
    tokio::spawn(async move {
        // Se detiene y se quita el contenedor/proceso; los datos van a la papelera.
        match runtime::for_server(&id).await {
            Ok(runtime) => {
                if let Err(e) = runtime.remove(&id).await {
                    tracing::warn!("Problema al quitar el entorno de ejecución de {id}: {e}");
                }
            }
            Err(e) => tracing::warn!("No pude quitar el entorno de ejecución de {id}: {e}"),
        }

        let dest_dir = root_clone.join(&id);
        if dest_dir.exists() {
            if let Err(e) = super::super::trash::trash_path(
                &root_clone,
                &tx_clone,
                &dest_dir,
                protocol::TrashKind::Server,
                &id,
            )
            .await
            {
                let _ = tx_clone.send(ServerEvent::Error {
                    message: format!(
                        "El contenedor se quitó, pero no pude mover la carpeta a la papelera: {e}"
                    ),
                });
                return;
            }
        }

        let _ = tx_clone.send(ServerEvent::Ack {
            ok: true,
            message: None,
        });
    });
}
