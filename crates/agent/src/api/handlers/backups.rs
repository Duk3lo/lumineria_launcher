use super::super::state::{with_busy_guard, AppState};
use crate::backups::{ensure_stopped, BackupError, Backups};
use crate::runtime::{self, ServerRuntime};
use protocol::{ServerEvent, TrashKind};
use std::future::Future;
use tokio::sync::mpsc;

type Tx = mpsc::UnboundedSender<ServerEvent>;

fn backups_of(state: &AppState, id: &str) -> Result<Backups, BackupError> {
    Backups::new(&state.root, &state.local_web_root, id)
}

/// Comprimir y extraer bloquean: van fuera del hilo async.
async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, BackupError> + Send + 'static,
) -> Result<T, BackupError> {
    tokio::task::spawn_blocking(job).await?
}

fn error_event(error: BackupError) -> ServerEvent {
    match error {
        BackupError::Runtime(e) => e.to_event(""),
        other => ServerEvent::Error {
            message: other.to_string(),
        },
    }
}

async fn send_list(state: &AppState, tx: &Tx, id: &str) {
    let listed = match backups_of(state, id) {
        Ok(backups) => blocking(move || backups.list()).await,
        Err(e) => Err(e),
    };
    let event = match listed {
        Ok(backups) => ServerEvent::BackupList {
            id: id.to_string(),
            backups,
        },
        Err(e) => error_event(e),
    };
    let _ = tx.send(event);
}

pub(crate) async fn list_backups(state: &AppState, tx: &Tx, id: String) {
    send_list(state, tx, &id).await;
}

/// Ejecuta aparte una operación sobre las copias de `id`, envía su resultado y
/// la lista actualizada.
fn spawn_operation<F, Fut>(state: &AppState, tx: &Tx, id: String, operation: F)
where
    F: FnOnce(AppState, Tx, String, Backups) -> Fut + Send + 'static,
    Fut: Future<Output = Result<String, BackupError>> + Send,
{
    let state = state.clone();
    let tx = tx.clone();
    tokio::spawn(async move {
        // Excluye actualizaciones y publicaciones del mismo servidor.
        with_busy_guard(state.busy.clone(), id.clone(), &tx, async {
            let result = async {
                let _worlds = runtime::lock_worlds()?;
                let backups = backups_of(&state, &id)?;
                operation(state.clone(), tx.clone(), id.clone(), backups).await
            }
            .await;
            let _ = tx.send(match result {
                Ok(message) => ServerEvent::Ack {
                    ok: true,
                    message: Some(message),
                },
                Err(e) => error_event(e),
            });
            send_list(&state, &tx, &id).await;
        })
        .await;
    });
}

pub(crate) async fn create_backup(state: &AppState, tx: &Tx, id: String, name: String) {
    spawn_operation(state, tx, id, |_, _, id, backups| async move {
        let runtime = runtime::for_server(&id).await?;
        ensure_stopped(runtime.status(&id).await)?;
        let message = format!("Copia '{name}' creada");
        blocking(move || backups.create(&name)).await?;
        Ok(message)
    });
}

pub(crate) async fn restore_backup(state: &AppState, tx: &Tx, id: String, name: String) {
    spawn_operation(state, tx, id, |_, _, id, backups| async move {
        let runtime = runtime::for_server(&id).await?;
        ensure_stopped(runtime.status(&id).await)?;
        let mut message = format!("Mundo restaurado desde '{name}'");
        let restore = blocking(move || backups.prepare_restore(&name)).await?;
        // Pudo arrancarse por fuera del agente mientras se extraía.
        let status = runtime.status(&id).await;
        if let Some(safety) = blocking(move || restore.apply(status)).await? {
            message += &format!(". El estado anterior quedó en '{safety}'");
        }
        Ok(message)
    });
}

pub(crate) async fn delete_backup(state: &AppState, tx: &Tx, id: String, name: String) {
    spawn_operation(state, tx, id, |state, tx, id, backups| async move {
        let path = backups.existing(&name)?;
        super::trash::trash_path(&state.root, &tx, &path, TrashKind::File, &id).await?;
        Ok(format!("Copia '{name}' movida a la papelera"))
    });
}
