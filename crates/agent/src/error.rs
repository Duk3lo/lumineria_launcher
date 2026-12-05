//! Errores tipados de las funciones internas del agente. Su `Display` es el
//! mensaje (en español) que acaba viéndose en el manager.

#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    /// Dato del cliente que no pasa la validación (id, host SSH, ruta remota).
    #[error("{0}")]
    InvalidInput(String),
    /// Ruta relativa con `..`, absoluta o con prefijo: no se acepta.
    #[error("ruta inválida o fuera del modpack: '{0}'")]
    PathNotAllowed(String),
    /// La ruta, una vez resueltos los symlinks, queda fuera del servidor.
    #[error("la ruta '{0}' sale del directorio del servidor")]
    OutsideServer(String),
    #[error("ruta inválida: '{0}'")]
    InvalidPath(String),
    #[error("no pude resolver '{path}': {source}")]
    Unresolvable {
        path: String,
        source: std::io::Error,
    },
}

impl AgentError {
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::InvalidInput(message.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_keeps_the_user_facing_messages() {
        assert_eq!(
            AgentError::PathNotAllowed("../x".into()).to_string(),
            "ruta inválida o fuera del modpack: '../x'"
        );
        assert_eq!(
            AgentError::OutsideServer("/a".into()).to_string(),
            "la ruta '/a' sale del directorio del servidor"
        );
        assert_eq!(AgentError::invalid("mal").to_string(), "mal");
    }
}
