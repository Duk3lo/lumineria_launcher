use super::{env_value, read_server_env};
use crate::api::state::AppState;
use crate::installer::installer;
use crate::runtime;
use protocol::ServerEvent;
use tokio::sync::mpsc;

pub(crate) async fn auto_update_server(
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
                message: "Instancia no válida para auto-actualización".into(),
            });
            return;
        };

        let mc_version = env_value(&env_data, "MC_VERSION").unwrap_or_else(|| "latest".into());
        let server_type = env_value(&env_data, "SERVER_TYPE").unwrap_or_else(|| "paper".into());
        let min_ram = env_value(&env_data, "MIN_RAM").unwrap_or_else(|| "1G".into());
        let max_ram = env_value(&env_data, "MAX_RAM").unwrap_or_else(|| "4G".into());

        if !matches!(server_type.as_str(), "paper" | "velocity" | "folia") {
            let _ = tx_clone.send(ServerEvent::Error {
                message: "Auto-actualización solo disponible en motores Vanilla/PaperMC".into(),
            });
            return;
        }
        let was_running = runtime::is_running(&id).await;
        if was_running {
            let _ = tx_clone.send(ServerEvent::PackwizLog {
                id: id.clone(),
                line: "⏸️ Deteniendo el servidor para actualizar el motor...".into(),
            });
            if let Err(e) = runtime::stop(&id).await {
                let _ = tx_clone
                    .send(e.to_event("No pude detener el servidor, aborto la actualización: "));
                return;
            }
        }

        let client = crate::api::utils::http_client();
        let _ = tx_clone.send(ServerEvent::InstallProgress {
            id: id.clone(),
            step: "Buscando actualizaciones estables...".into(),
            percentage: 20,
        });

        let result = installer::install_papermc(
            client,
            &server_type,
            &mc_version,
            &dest_dir,
            &id,
            &tx_clone,
            &min_ram,
            &max_ram,
        )
        .await
        .map(|_| ());

        if let Err(e) = result {
            let _ = tx_clone.send(ServerEvent::Error {
                message: format!("Error al actualizar: {e}"),
            });
            return;
        }
        if let Err(e) = runtime::prepare(&id, &dest_dir, &server_type, &mc_version).await {
            let _ = tx_clone.send(e.to_event("No pude recrear el entorno de ejecución: "));
            return;
        }

        if was_running {
            let _ = tx_clone.send(ServerEvent::PackwizLog {
                id: id.clone(),
                line: "▶️ Reiniciando el servidor...".into(),
            });
            if let Err(e) = runtime::start(&id).await {
                let _ = tx_clone.send(e.to_event("No pude reiniciar el servidor: "));
                return;
            }
        }

        let _ = tx_clone.send(ServerEvent::Ack {
            ok: true,
            message: Some(if was_running {
                "Motor actualizado y servidor reiniciado.".into()
            } else {
                "Motor actualizado. Se usará al iniciar.".into()
            }),
        });
    });
}
