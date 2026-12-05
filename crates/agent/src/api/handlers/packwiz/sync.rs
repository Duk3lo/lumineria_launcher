use super::init::ensure_packwiz_initialized;
use super::listing::remove_client_only_files;
use crate::api::state::AppState;
use crate::installer::installer;
use crate::runtime;
use crate::system::packwiz;
use protocol::ServerEvent;
use tokio::sync::mpsc;

pub(super) async fn sync_mods_to_running_server(
    dest_dir: &std::path::Path,
    id: &str,
    tx: &mpsc::UnboundedSender<ServerEvent>,
) -> anyhow::Result<()> {
    if runtime::is_pack_only(dest_dir).await {
        return Ok(());
    }
    let was_running = runtime::is_running(id).await;

    if was_running {
        let _ = tx.send(ServerEvent::PackwizLog {
            id: id.to_string(),
            line: "⏸️ Deteniendo el servidor para actualizar mods...".into(),
        });
        runtime::stop(id).await?;
    }

    let client = crate::api::utils::http_client();
    let sync_result =
        installer::sync_server_mods(client, "packwiz/pack.toml", dest_dir, id, tx).await;

    if sync_result.is_ok() {
        let packwiz_dir = dest_dir.join("packwiz");
        remove_client_only_files(dest_dir, &packwiz_dir, id, tx).await;
    }

    if was_running {
        let _ = tx.send(ServerEvent::PackwizLog {
            id: id.to_string(),
            line: "▶️ Reiniciando el servidor...".into(),
        });
        runtime::start(id).await?;
    }

    sync_result
}

pub(crate) async fn sync_to_server(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
) {
    let tx_clone = tx.clone();
    let root_clone = state.root.clone();
    tokio::spawn(async move {
        let dest_dir = root_clone.join(&id);
        let pack_dir = dest_dir.join("packwiz");
        let _ = tx_clone.send(ServerEvent::PackwizLog {
            id: id.clone(),
            line:
                "> Sincronizando mods/plugins solo con este servidor (sin publicar a clientes)..."
                    .into(),
        });

        let packwiz_bin = match packwiz::ensure().await {
            Ok(bin) => bin,
            Err(e) => {
                let _ = tx_clone.send(ServerEvent::Error {
                    message: e.to_string(),
                });
                return;
            }
        };
        if let Err(e) =
            ensure_packwiz_initialized(&dest_dir, &pack_dir, &packwiz_bin, &id, &tx_clone).await
        {
            let _ = tx_clone.send(ServerEvent::PackwizLog {
                id: id.clone(),
                line: format!("❌ {}", e),
            });
            return;
        }

        match packwiz::refresh(&pack_dir).await {
            Ok(log) if log.is_empty() => {}
            Ok(log) => {
                let _ = tx_clone.send(ServerEvent::PackwizLog {
                    id: id.clone(),
                    line: log,
                });
            }
            Err(e) => {
                let _ = tx_clone.send(ServerEvent::Error {
                    message: e.to_string(),
                });
                return;
            }
        }

        match sync_mods_to_running_server(&dest_dir, &id, &tx_clone).await {
            Ok(()) => {
                let _ = tx_clone.send(ServerEvent::Ack {
                    ok: true,
                    message: Some("Mods/plugins sincronizados solo en este servidor (no se publicó nada para clientes).".into()),
                });
            }
            Err(e) => {
                let _ = tx_clone.send(ServerEvent::Error {
                    message: format!("Error al sincronizar mods/plugins con el servidor: {e}"),
                });
            }
        }
    });
}
