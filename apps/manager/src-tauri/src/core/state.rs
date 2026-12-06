use super::agent_client::AgentConnection;
use std::path::PathBuf;
use tauri_plugin_shell::process::CommandChild;
use tokio::sync::Mutex;

pub struct AppState {
    pub connection: Mutex<Option<AgentConnection>>,
    /// Agente local lanzado como sidecar; se mata al reiniciarlo o al salir.
    pub local_agent: Mutex<Option<CommandChild>>,
    /// Rutas del último arrastre de archivos al manager. Solo estas se leen.
    pub dropped_jars: std::sync::Mutex<Vec<PathBuf>>,
}
