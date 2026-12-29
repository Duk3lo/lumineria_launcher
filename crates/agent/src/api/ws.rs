use super::handlers::{change_label, handle_request, request_server_id};
use super::state::AppState;
use crate::publisher::PublishTarget;
use crate::system::packwiz::{self, InstallState};
use anyhow::Result;
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        State,
    },
    response::IntoResponse,
    routing::get,
    Router,
};
use futures_util::{SinkExt, StreamExt};
use protocol::{ClientRequest, ServerEvent, PROTOCOL_VERSION};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::{broadcast, mpsc, watch, Mutex, RwLock};
use tokio::task::JoinHandle;

pub async fn serve(
    root: PathBuf,
    bind: String,
    publish_target: PublishTarget,
    domain: String,
    token: String,
    local_web_root: PathBuf,
) -> Result<()> {
    crate::runtime::init(&root).await;
    packwiz::init(&root);
    // En segundo plano: el WebSocket acepta conexiones mientras se instala.
    // El error ya queda registrado y llega al manager por el estado.
    tokio::spawn(packwiz::ensure());
    let state = AppState {
        root: Arc::new(root),
        publish_target: Arc::new(RwLock::new(publish_target)),
        local_web_root: Arc::new(local_web_root),
        domain: Arc::new(RwLock::new(domain)),
        token: Arc::new(token),
        busy: Arc::new(Mutex::new(HashSet::new())),
        activity: broadcast::channel(64).0,
    };
    tokio::spawn(crate::trash::purge_loop(state.root.as_ref().clone()));
    tokio::spawn(super::handlers::sync::watch(state.clone()));
    let app = Router::new()
        .route("/ws", get(ws_handler))
        .with_state(state);
    tracing::info!("Agente escuchando en {bind} (recordá: solo detrás de un túnel SSH)");
    let listener = tokio::net::TcpListener::bind(&bind).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    headers: axum::http::HeaderMap,
    axum::extract::Query(params): axum::extract::Query<HashMap<String, String>>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    // Preferimos la cabecera `Authorization: Bearer`; `?token=` sigue valiendo
    // por compatibilidad con clientes antiguos.
    let provided = bearer_token(&headers)
        .or_else(|| params.get("token").map(String::as_str))
        .unwrap_or("");
    let Some(identity) = authenticate(provided, &state) else {
        return (
            axum::http::StatusCode::UNAUTHORIZED,
            "token inválido o ausente",
        )
            .into_response();
    };

    ws.max_message_size(64 * 1024 * 1024)
        .max_frame_size(64 * 1024 * 1024)
        .on_upgrade(move |socket| handle_socket(socket, state, identity))
        .into_response()
}

/// Quién está al otro lado de una conexión.
struct Identity {
    name: String,
    /// Clave personal; `None` para el token principal del agente.
    key: Option<String>,
}

impl Identity {
    /// `false` en cuanto se revoca la clave personal.
    fn still_allowed(&self, root: &std::path::Path) -> bool {
        self.key
            .as_deref()
            .is_none_or(|key| crate::users::find(root, key).is_some())
    }
}

fn authenticate(provided: &str, state: &AppState) -> Option<Identity> {
    if token_matches(provided, &state.token) {
        return Some(Identity {
            name: "admin".into(),
            key: None,
        });
    }
    let name = crate::users::find(&state.root, provided)?;
    Some(Identity {
        name,
        key: Some(provided.to_string()),
    })
}

fn bearer_token(headers: &axum::http::HeaderMap) -> Option<&str> {
    headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(str::trim)
}

/// Comparación en tiempo constante respecto al contenido (solo filtra la longitud).
fn token_matches(provided: &str, expected: &str) -> bool {
    let a = provided.as_bytes();
    let b = expected.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Valida el primer mensaje del cliente. `Ok` lleva la respuesta `Welcome`;
/// `Err` el mensaje (en español) que se le devuelve antes de cerrar.
fn check_hello(first: &str) -> Result<ServerEvent, String> {
    let incompatible = |detail: &str| {
        format!(
            "El agente (protocolo v{PROTOCOL_VERSION}) no es compatible con este manager: {detail}. \
             Actualiza el manager y el agente a la misma versión."
        )
    };
    match serde_json::from_str::<ClientRequest>(first) {
        Ok(ClientRequest::Hello { version, .. }) if version == PROTOCOL_VERSION => {
            Ok(ServerEvent::Welcome {
                version: PROTOCOL_VERSION,
                agent_version: env!("CARGO_PKG_VERSION").to_string(),
                runtimes: crate::runtime::available(),
                capabilities: capabilities(crate::invites::enabled()),
            })
        }
        Ok(ClientRequest::Hello { version, .. }) => Err(incompatible(&format!(
            "el manager habla el protocolo v{version}"
        ))),
        _ => Err(incompatible(
            "el manager no envió el saludo inicial (es anterior)",
        )),
    }
}

/// Espera el `Hello` y responde `Welcome`. `false` si hay que cerrar.
async fn handshake(
    sink: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    stream: &mut futures_util::stream::SplitStream<WebSocket>,
) -> bool {
    let first = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while let Some(Ok(msg)) = stream.next().await {
            if let Message::Text(text) = msg {
                return Some(text.to_string());
            }
        }
        None
    })
    .await;
    let Ok(Some(first)) = first else {
        return false;
    };
    let (reply, accepted) = match check_hello(&first) {
        Ok(welcome) => (welcome, true),
        Err(message) => (ServerEvent::Error { message }, false),
    };
    let Ok(json) = serde_json::to_string(&reply) else {
        return false;
    };
    sink.send(Message::Text(json.into())).await.is_ok() && accepted
}

async fn handle_socket(socket: WebSocket, state: AppState, identity: Identity) {
    static NEXT_CONNECTION: AtomicU64 = AtomicU64::new(0);
    let connection = NEXT_CONNECTION.fetch_add(1, Ordering::Relaxed);
    let (mut sink, mut stream) = socket.split();
    if !handshake(&mut sink, &mut stream).await {
        let _ = sink.close().await;
        return;
    }
    let (tx, mut rx) = mpsc::unbounded_channel::<ServerEvent>();

    let writer_task = tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            let Ok(json) = serde_json::to_string(&event) else {
                continue;
            };
            if sink.send(Message::Text(json.into())).await.is_err() {
                break;
            }
        }
    });

    let poll_root = state.root.clone();
    let poll_tx = tx.clone();
    let poll_task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(4));
        loop {
            interval.tick().await;
            if let Ok(list) = crate::docker::discovery::discover(&poll_root).await {
                if poll_tx
                    .send(ServerEvent::Servers { servers: list })
                    .is_err()
                {
                    break;
                }
            }
        }
    });

    let install_task = tokio::spawn(forward_install_state(packwiz::subscribe(), tx.clone()));

    let activity_task = tokio::spawn(forward_activity(
        state.activity.subscribe(),
        connection,
        tx.clone(),
    ));

    let mut log_tasks: HashMap<String, JoinHandle<()>> = HashMap::new();
    let mut access_check = tokio::time::interval(std::time::Duration::from_secs(4));

    loop {
        // Se comprueba también sin peticiones: una clave revocada deja de
        // recibir datos en pocos segundos.
        let msg = tokio::select! {
            msg = stream.next() => msg,
            _ = access_check.tick() => {
                if identity.still_allowed(&state.root) {
                    continue;
                }
                break;
            }
        };
        let Some(Ok(msg)) = msg else { break };
        let Message::Text(text) = msg else { continue };
        if !identity.still_allowed(&state.root) {
            break;
        }
        let request: ClientRequest = match serde_json::from_str(&text) {
            Ok(r) => r,
            Err(e) => {
                let _ = tx.send(ServerEvent::Error {
                    message: format!("mensaje inválido: {e}"),
                });
                continue;
            }
        };
        if let Some(event) = activity_event(&identity.name, &request) {
            // Falla solo si no hay nadie más escuchando.
            let _ = state.activity.send((connection, event));
        }
        handle_request(request, &state, &tx, &mut log_tasks).await;
    }

    for (_, handle) in log_tasks {
        handle.abort();
    }
    poll_task.abort();
    install_task.abort();
    activity_task.abort();
    writer_task.abort();
}

fn activity_event(user: &str, request: &ClientRequest) -> Option<ServerEvent> {
    Some(ServerEvent::Activity {
        user: user.to_string(),
        action: change_label(request)?.to_string(),
        server: request_server_id(request).map(str::to_string),
    })
}

/// Reenvía lo que piden las demás conexiones.
async fn forward_activity(
    mut activity: broadcast::Receiver<(u64, ServerEvent)>,
    connection: u64,
    tx: mpsc::UnboundedSender<ServerEvent>,
) {
    loop {
        match activity.recv().await {
            Ok((origin, event)) if origin != connection => {
                if tx.send(event).is_err() {
                    break;
                }
            }
            Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}

/// Muestra en el manager la instalación de dependencias, también la que ya
/// estaba en curso (o había fallado) al conectarse.
async fn forward_install_state(
    mut state: watch::Receiver<InstallState>,
    tx: mpsc::UnboundedSender<ServerEvent>,
) {
    let mut announced = false;
    loop {
        let event = install_event(&state.borrow_and_update(), announced);
        if let Some(event) = event {
            announced = true;
            if tx.send(event).is_err() {
                break;
            }
        }
        if state.changed().await.is_err() {
            break;
        }
    }
}

/// `announced`: si este cliente ya vio algo de la instalación.
fn install_event(state: &InstallState, announced: bool) -> Option<ServerEvent> {
    match state {
        InstallState::Installing { step, percentage } => Some(ServerEvent::InstallProgress {
            id: "packwiz".into(),
            step: step.to_string(),
            percentage: *percentage,
        }),
        // No es un `Ack`: no lleva id y se confundiría con el de otra operación.
        InstallState::Ready if announced => Some(ServerEvent::InstallProgress {
            id: "packwiz".into(),
            step: "packwiz instalado y listo".into(),
            percentage: 100,
        }),
        InstallState::Failed(message) => Some(ServerEvent::Error {
            message: message.clone(),
        }),
        InstallState::Idle | InstallState::Ready => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{header::AUTHORIZATION, HeaderMap, HeaderValue};

    #[test]
    fn bearer_token_is_read_from_authorization_header() {
        let mut headers = HeaderMap::new();
        assert_eq!(bearer_token(&headers), None);
        headers.insert(AUTHORIZATION, HeaderValue::from_static("Bearer abc123"));
        assert_eq!(bearer_token(&headers), Some("abc123"));
        headers.insert(AUTHORIZATION, HeaderValue::from_static("Basic abc123"));
        assert_eq!(bearer_token(&headers), None);
    }

    #[test]
    fn hello_with_same_version_gets_welcome() {
        let hello =
            format!(r#"{{"type":"hello","version":{PROTOCOL_VERSION},"client":"manager/0.1"}}"#);
        assert!(matches!(
            check_hello(&hello),
            Ok(ServerEvent::Welcome {
                version: PROTOCOL_VERSION,
                ..
            })
        ));
    }

    #[test]
    fn hello_with_other_version_is_rejected_with_clear_message() {
        let hello = r#"{"type":"hello","version":999,"client":"manager"}"#;
        let err = check_hello(hello).unwrap_err();
        assert!(err.contains("v999") && err.contains("Actualiza"));
    }

    #[test]
    fn old_manager_without_hello_gets_clear_error() {
        let err = check_hello(r#"{"type":"list_servers"}"#).unwrap_err();
        assert!(err.contains("saludo inicial"));
        assert!(check_hello("basura").is_err());
    }

    #[test]
    fn ready_is_only_announced_to_clients_that_saw_the_install() {
        assert!(install_event(&InstallState::Ready, false).is_none());
        assert!(install_event(&InstallState::Idle, false).is_none());
        assert!(matches!(
            install_event(&InstallState::Ready, true),
            Some(ServerEvent::InstallProgress {
                percentage: 100,
                ..
            })
        ));
        assert!(matches!(
            install_event(&InstallState::Failed("x".into()), false),
            Some(ServerEvent::Error { .. })
        ));
    }

    #[test]
    fn only_changes_are_announced() {
        assert!(activity_event("ana", &ClientRequest::ListServers).is_none());
        let stop = ClientRequest::StopServer {
            id: "survival".into(),
        };
        assert!(matches!(
            activity_event("ana", &stop),
            Some(ServerEvent::Activity { user, server: Some(server), .. })
                if user == "ana" && server == "survival"
        ));
    }

    #[test]
    fn token_matches_requires_exact_value() {
        assert!(token_matches("abc", "abc"));
        assert!(!token_matches("abd", "abc"));
        assert!(!token_matches("", "abc"));
    }
}

fn capabilities(invites: bool) -> Vec<String> {
    let mut list = vec![
        "event_bridge".into(),
        "pack_server".into(),
        "project_modes".into(),
        "studio_selection".into(),
        "pack_catalog".into(),
        "published_sync".into(),
        "github_login".into(),
    ];
    if invites {
        list.push("pack_invites".into());
    }
    list
}
#[test]
fn solo_anuncia_invitaciones_con_servidor_publico() {
    assert_eq!(
        capabilities(false),
        [
            "event_bridge",
            "pack_server",
            "project_modes",
            "studio_selection",
            "pack_catalog",
            "published_sync",
            "github_login"
        ]
    );
    assert_eq!(
        capabilities(true),
        [
            "event_bridge",
            "pack_server",
            "project_modes",
            "studio_selection",
            "pack_catalog",
            "published_sync",
            "github_login",
            "pack_invites"
        ]
    );
}
