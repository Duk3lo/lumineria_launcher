use super::super::state::AppState;
use crate::runtime::{self, RuntimeError, ServerRuntime};
use protocol::ServerEvent;
use std::collections::HashMap;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

pub(crate) async fn subscribe_logs(
    tx: &mpsc::UnboundedSender<ServerEvent>,
    log_tasks: &mut HashMap<String, JoinHandle<()>>,
    id: String,
) {
    if let Some(handle) = log_tasks.get(&id) {
        if !handle.is_finished() {
            return;
        }
    }

    let (line_tx, mut line_rx) = mpsc::unbounded_channel::<String>();
    let container_id = id.clone();
    tokio::spawn(async move {
        // Sin runtime no hay logs que seguir: el manager ya avisa de ello.
        let Ok(runtime) = runtime::for_server(&container_id).await else {
            return;
        };
        let mut first = true;
        loop {
            if line_tx.is_closed() {
                break;
            }
            let tail = if first { 100 } else { 0 };
            if let Err(e) = runtime
                .stream_logs(&container_id, tail, line_tx.clone())
                .await
            {
                tracing::warn!("stream_logs para '{container_id}' terminó con error: {e}");
            }
            first = false;
            if line_tx.is_closed() {
                break;
            }
            if runtime.status(&container_id).await != protocol::ServerStatus::Running {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
    });
    let event_tx = tx.clone();
    let event_id = id.clone();
    let handle = tokio::spawn(async move {
        while let Some(line) = line_rx.recv().await {
            if event_tx
                .send(ServerEvent::LogLine {
                    id: event_id.clone(),
                    line,
                })
                .is_err()
            {
                break;
            }
        }
    });
    log_tasks.insert(id, handle);
}

pub(crate) fn unsubscribe_logs(log_tasks: &mut HashMap<String, JoinHandle<()>>, id: String) {
    if let Some(handle) = log_tasks.remove(&id) {
        handle.abort();
    }
}

pub(crate) async fn send_console_command(
    _state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    command: String,
) {
    let tx_clone = tx.clone();

    tokio::spawn(async move {
        let result = async {
            let runtime = runtime::for_server(&id).await?;
            if runtime.status(&id).await != protocol::ServerStatus::Running {
                return Err(RuntimeError::Other(
                    "El servidor está detenido, iníciálo antes de mandar comandos.".into(),
                ));
            }
            runtime.send_command(&id, &command).await
        }
        .await;
        if let Err(e) = result {
            let _ = tx_clone.send(e.to_event("No pude enviar el comando: "));
        }
    });
}
