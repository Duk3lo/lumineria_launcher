use crate::error::ManagerError;
use futures_util::{SinkExt, StreamExt};
use protocol::{ClientRequest, ServerEvent, PROTOCOL_VERSION};
use tauri::{AppHandle, Emitter};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

pub struct AgentConnection {
    tx: mpsc::UnboundedSender<ClientRequest>,
}

impl AgentConnection {
    pub fn send(&self, request: ClientRequest) -> Result<(), ManagerError> {
        self.tx
            .send(request)
            .map_err(|e| ManagerError::SendFailed(e.to_string()))
    }
}

/// Fallo al abrir la conexión: los de red se reintentan; la incompatibilidad no.
#[derive(Debug)]
pub enum ConnectError {
    Network(anyhow::Error),
    /// Mensaje listo para mostrar al usuario.
    Incompatible(String),
}

const WRONG_VERSION: &str =
    "El agente es de otra versión: actualiza el agente y el manager a la misma versión.";

/// Interpreta la primera respuesta del agente al `Hello`. `Ok` lleva el
/// `Welcome` para reenviarlo a la interfaz (lista de runtimes disponibles).
fn check_welcome(first: &str) -> Result<ServerEvent, String> {
    match serde_json::from_str::<ServerEvent>(first) {
        Ok(ServerEvent::Welcome { version, .. }) if version != PROTOCOL_VERSION => Err(format!(
            "{WRONG_VERSION} (el agente usa el protocolo v{version}, el manager v{PROTOCOL_VERSION})"
        )),
        Ok(welcome @ ServerEvent::Welcome { .. }) => Ok(welcome),
        // El agente nuevo explica el motivo en su error.
        Ok(ServerEvent::Error { message }) if message.contains("no es compatible") => Err(message),
        // Un agente anterior al saludo no entiende `hello` y responde otra cosa.
        _ => Err(WRONG_VERSION.to_string()),
    }
}

pub async fn connect(app: AppHandle, url: String) -> Result<AgentConnection, ConnectError> {
    let mut config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default();
    config.max_message_size = Some(64 * 1024 * 1024);
    config.max_frame_size = Some(64 * 1024 * 1024);

    let (ws_stream, _) = tokio_tungstenite::connect_async_with_config(&url, Some(config), false)
        .await
        .map_err(|e| ConnectError::Network(e.into()))?;
    let (mut write, mut read) = ws_stream.split();

    let hello = ClientRequest::Hello {
        version: PROTOCOL_VERSION,
        client: format!("manager/{}", env!("CARGO_PKG_VERSION")),
    };
    let hello = serde_json::to_string(&hello).map_err(|e| ConnectError::Network(e.into()))?;
    write
        .send(Message::Text(hello.into()))
        .await
        .map_err(|e| ConnectError::Network(e.into()))?;
    let first = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while let Some(msg) = read.next().await {
            match msg {
                Ok(Message::Text(text)) => return Ok(text.to_string()),
                Ok(_) => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(String::new())
    })
    .await;
    match first {
        Ok(Ok(text)) => {
            let welcome = check_welcome(&text).map_err(ConnectError::Incompatible)?;
            // La interfaz ya escucha: se entera de qué runtimes tiene el agente.
            let _ = app.emit("server-event", welcome);
        }
        Ok(Err(e)) => return Err(ConnectError::Network(e.into())),
        // Sin respuesta: un agente anterior al saludo no contesta a `hello`.
        Err(_) => return Err(ConnectError::Incompatible(WRONG_VERSION.to_string())),
    }

    let (tx, mut rx) = mpsc::unbounded_channel::<ClientRequest>();

    tokio::spawn(async move {
        while let Some(request) = rx.recv().await {
            let Ok(json) = serde_json::to_string(&request) else {
                continue;
            };
            if write.send(Message::Text(json.into())).await.is_err() {
                break;
            }
        }
    });

    tokio::spawn(async move {
        while let Some(Ok(msg)) = read.next().await {
            let Message::Text(text) = msg else { continue };
            let Ok(event) = serde_json::from_str::<ServerEvent>(text.as_str()) else {
                continue;
            };
            let _ = app.emit("server-event", event);
        }
    });

    Ok(AgentConnection { tx })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn welcome_with_same_version_is_accepted() {
        let ok =
            format!(r#"{{"type":"welcome","version":{PROTOCOL_VERSION},"agent_version":"0.1.0"}}"#);
        assert!(check_welcome(&ok).is_ok());
    }

    #[test]
    fn welcome_keeps_the_runtimes_for_the_interface() {
        let json = format!(
            r#"{{"type":"welcome","version":{PROTOCOL_VERSION},"agent_version":"0.1.0","runtimes":["podman"]}}"#
        );
        match check_welcome(&json) {
            Ok(ServerEvent::Welcome { runtimes, .. }) => assert_eq!(runtimes, ["podman"]),
            other => panic!("resultado inesperado: {other:?}"),
        }
    }

    #[test]
    fn other_version_or_old_agent_gives_clear_message() {
        let other = r#"{"type":"welcome","version":99,"agent_version":"9.9"}"#;
        assert!(check_welcome(other).unwrap_err().contains("otra versión"));
        let old = r#"{"type":"error","message":"mensaje inválido: unknown variant `hello`"}"#;
        assert!(check_welcome(old).unwrap_err().contains("otra versión"));
        let servers = r#"{"type":"servers","servers":[]}"#;
        assert!(check_welcome(servers).unwrap_err().contains("otra versión"));
    }

    #[test]
    fn agent_incompatibility_message_is_kept() {
        let msg = "El agente (protocolo v2) no es compatible con este manager: x. Actualiza.";
        let json = serde_json::to_string(&ServerEvent::Error {
            message: msg.into(),
        })
        .unwrap();
        assert_eq!(check_welcome(&json).unwrap_err(), msg);
    }
}
