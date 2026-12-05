//! Error de los comandos Tauri. Se serializa como `{ kind, message }` para
//! que el frontend pueda decidir qué mostrar sin interpretar el texto.

use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

#[derive(Debug, thiserror::Error)]
pub enum ManagerError {
    #[error("No conectado al agente todavía: llama a connect_agent primero")]
    NotConnected,
    #[error("No pude enviar el mensaje al agente: {0}")]
    SendFailed(String),
    #[error("No pude conectar tras varios intentos: {0}")]
    ConnectFailed(String),
    /// El agente habla otro protocolo; el mensaje ya está listo para mostrar.
    #[error("{0}")]
    IncompatibleAgent(String),
    /// Dato que no pasa la validación local.
    #[error("{0}")]
    InvalidInput(String),
    #[error("Error de disco: {0}")]
    Io(#[from] std::io::Error),
    #[error("Error de formato: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Tauri(#[from] tauri::Error),
    #[error("No pude lanzar el agente local: {0}")]
    Sidecar(#[from] tauri_plugin_shell::Error),
    #[error("Error de red: {0}")]
    Network(String),
}

impl ManagerError {
    /// Identificador estable para el frontend.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::NotConnected => "not_connected",
            Self::SendFailed(_) => "send_failed",
            Self::ConnectFailed(_) => "connect_failed",
            Self::IncompatibleAgent(_) => "incompatible_agent",
            Self::InvalidInput(_) => "invalid_input",
            Self::Io(_) => "io",
            Self::Json(_) => "json",
            Self::Tauri(_) => "tauri",
            Self::Sidecar(_) => "sidecar",
            Self::Network(_) => "network",
        }
    }
}

impl From<reqwest::Error> for ManagerError {
    fn from(e: reqwest::Error) -> Self {
        Self::Network(e.to_string())
    }
}

impl Serialize for ManagerError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut s = serializer.serialize_struct("ManagerError", 2)?;
        s.serialize_field("kind", self.kind())?;
        s.serialize_field("message", &self.to_string())?;
        s.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_as_kind_and_message() {
        let json = serde_json::to_value(ManagerError::NotConnected).unwrap();
        assert_eq!(json["kind"], "not_connected");
        assert!(json["message"].as_str().unwrap().contains("No conectado"));

        let json =
            serde_json::to_value(ManagerError::IncompatibleAgent("otra versión".into())).unwrap();
        assert_eq!(json["kind"], "incompatible_agent");
        assert_eq!(json["message"], "otra versión");
    }
}
