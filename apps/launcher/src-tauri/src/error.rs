//! Error tipado del launcher para los comandos Tauri.
//!
//! Se serializa como `{ "kind": "...", "message": "..." }`. El frontend
//! (`src/js/core/tauri.js`) lo convierte en un `Error` con `kind` y cuyo
//! `toString()` es el mensaje, de modo que el código que trataba el error como
//! cadena sigue funcionando.

use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

#[derive(Debug, thiserror::Error)]
pub enum LauncherError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Network(String),
    #[error("{0}")]
    Keyring(String),
    #[error("{0}")]
    Validation(String),
    #[error("{0}")]
    NotFound(String),
    #[error("Cancelado por el usuario")]
    Cancelled,
    #[error("{0}")]
    Other(String),
}

impl LauncherError {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Io(_) => "io",
            Self::Json(_) => "json",
            Self::Network(_) => "network",
            Self::Keyring(_) => "keyring",
            Self::Validation(_) => "validation",
            Self::NotFound(_) => "not_found",
            Self::Cancelled => "cancelled",
            Self::Other(_) => "other",
        }
    }
}

impl Serialize for LauncherError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut st = serializer.serialize_struct("LauncherError", 2)?;
        st.serialize_field("kind", self.kind())?;
        st.serialize_field("message", &self.to_string())?;
        st.end()
    }
}

impl From<String> for LauncherError {
    fn from(s: String) -> Self {
        Self::Other(s)
    }
}

impl From<&str> for LauncherError {
    fn from(s: &str) -> Self {
        Self::Other(s.to_string())
    }
}

impl From<reqwest::Error> for LauncherError {
    fn from(e: reqwest::Error) -> Self {
        Self::Network(e.to_string())
    }
}

impl From<tauri::Error> for LauncherError {
    fn from(e: tauri::Error) -> Self {
        Self::Other(e.to_string())
    }
}

impl From<keyring::Error> for LauncherError {
    fn from(e: keyring::Error) -> Self {
        Self::Keyring(e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializa_kind_y_message() {
        let v = serde_json::to_value(LauncherError::Validation("id malo".into())).unwrap();
        assert_eq!(
            v,
            serde_json::json!({ "kind": "validation", "message": "id malo" })
        );
        let v = serde_json::to_value(LauncherError::Cancelled).unwrap();
        assert_eq!(v["kind"], "cancelled");
        let io = std::io::Error::new(std::io::ErrorKind::NotFound, "falta");
        assert_eq!(
            serde_json::to_value(LauncherError::from(io)).unwrap()["kind"],
            "io"
        );
    }

    #[test]
    fn string_se_convierte_en_other() {
        let e: LauncherError = "x".to_string().into();
        assert_eq!(e.kind(), "other");
    }
}
