use super::{env_value, read_server_env};
use crate::api::state::AppState;
use crate::runtime::{self, ServerRuntime};
use protocol::ServerEvent;
use std::collections::HashMap;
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

        let Some(env_data) = read_server_env(&root_clone, &id).await else {
            let _ = tx_clone.send(ServerEvent::Error {
                message: "No encontré la configuración.".into(),
            });
            return;
        };

        let server_type = env_value(&env_data, "SERVER_TYPE").unwrap_or_else(|| "paper".into());
        let mc_version = env_value(&env_data, "MC_VERSION").unwrap_or_else(|| "latest".into());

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
    // No se mueve la carpeta mientras se copian o restauran mundos.
    let worlds = match runtime::worlds_in_use() {
        Ok(guard) => guard,
        Err(e) => {
            let _ = tx.send(e.to_event(&format!("{id}: ")));
            return;
        }
    };
    if let Some(handle) = log_tasks.remove(&id) {
        handle.abort();
    }

    let tx_clone = tx.clone();
    let root_clone = state.root.clone();
    tokio::spawn(async move {
        let _worlds = worlds;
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
