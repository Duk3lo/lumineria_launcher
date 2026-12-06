use super::servers::send;
use crate::core::state::AppState;
use crate::error::ManagerError;
use protocol::ClientRequest;
use tauri::State;

#[tauri::command]
pub async fn list_backups(state: State<'_, AppState>, id: String) -> Result<(), ManagerError> {
    send(&state, ClientRequest::ListBackups { id }).await
}

#[tauri::command]
pub async fn create_backup(
    state: State<'_, AppState>,
    id: String,
    name: String,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::CreateBackup { id, name }).await
}

#[tauri::command]
pub async fn restore_backup(
    state: State<'_, AppState>,
    id: String,
    name: String,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::RestoreBackup { id, name }).await
}

#[tauri::command]
pub async fn delete_backup(
    state: State<'_, AppState>,
    id: String,
    name: String,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::DeleteBackup { id, name }).await
}
