use super::agent_client::AgentConnection;
use tauri_plugin_shell::process::CommandChild;
use tokio::sync::Mutex;

pub struct AppState {
    pub connection: Mutex<Option<AgentConnection>>,
    /// Agente local lanzado como sidecar; se mata al reiniciarlo o al salir.
    pub local_agent: Mutex<Option<CommandChild>>,
}
