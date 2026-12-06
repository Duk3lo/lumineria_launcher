use serde::Deserialize;
use std::sync::Arc;
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;

use crate::auth::offline::is_valid_minecraft_username;
use crate::auth::session::list_accounts;
use crate::discord::{now_ts, DiscordCommand, DiscordHandle};
use crate::presence::{
    update_game_status, update_instance_status, GameMode, GameStatus, RunningInstance,
};

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ModEvent {
    ServerJoin {
        host: String,
        port: u16,
    },
    ServerLeave,
    GameState {
        profile_id: String,
        mode: GameMode,
        dimension: Option<String>,
        players_online: i32,
    },
    StatusUpdate {
        profile_id: String,
        players_online: i32,
        max_players: i32,
        server_name: Option<String>,
        server_icon: Option<String>,
    },
    /// El servidor pidió entrar con otro nombre. Solo se pregunta al jugador: nada cambia sin confirmarlo.
    RenameRequest {
        profile_id: String,
        name: String,
    },
}

pub async fn start_ipc_bridge(
    app: AppHandle,
    discord: DiscordHandle,
    running_instances: Arc<Mutex<Vec<RunningInstance>>>,
) -> std::io::Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();

    tokio::spawn(async move {
        loop {
            if let Ok((socket, _)) = listener.accept().await {
                let app = app.clone();
                let discord = discord.clone();
                let running_instances = running_instances.clone();
                tokio::spawn(handle_connection(socket, app, discord, running_instances));
            }
        }
    });

    Ok(port)
}

async fn handle_connection(
    socket: TcpStream,
    app: AppHandle,
    discord: DiscordHandle,
    running_instances: Arc<Mutex<Vec<RunningInstance>>>,
) {
    let mut reader = BufReader::new(socket);
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line).await {
            Ok(0) => break,
            Ok(_) => {
                if let Ok(event) = serde_json::from_str::<ModEvent>(line.trim()) {
                    handle_event(event, &app, &discord, &running_instances).await;
                }
            }
            Err(_) => break,
        }
    }
}

async fn handle_event(
    event: ModEvent,
    app: &AppHandle,
    discord: &DiscordHandle,
    running_instances: &Arc<Mutex<Vec<RunningInstance>>>,
) {
    match event {
        ModEvent::RenameRequest { profile_id, name } => {
            handle_rename_request(app, running_instances, &profile_id, &name).await;
        }
        ModEvent::GameState {
            profile_id,
            mode,
            dimension,
            players_online,
        } => {
            let game = GameStatus {
                mode,
                dimension,
                players_online,
            };
            update_game_status(running_instances, discord, &profile_id, game).await;
        }
        ModEvent::StatusUpdate {
            profile_id,
            players_online,
            max_players,
            server_name,
            server_icon,
        } => {
            update_instance_status(
                running_instances,
                discord,
                &profile_id,
                players_online,
                max_players,
                server_name,
                server_icon,
            )
            .await;
        }
        ModEvent::ServerJoin { host, port } => {
            let (state_text, large_text) = match ping_server(&host, port).await {
                Some((motd, _favicon)) => (motd, format!("{}:{}", host, port)),
                None => (
                    "Conectado a un servidor".to_string(),
                    format!("{}:{}", host, port),
                ),
            };

            discord.send(DiscordCommand::UpdateActivity {
                details: "Jugando en un servidor".into(),
                state: state_text,
                large_image: Some("server_default".into()),
                large_text: Some(large_text),
                small_image: Some("launcher_icon".into()),
                small_text: Some("Lumineria Launcher".into()),
                start_timestamp: Some(now_ts()),
                party_size: None,
            });
        }
        ModEvent::ServerLeave => {
            discord.send(DiscordCommand::UpdateActivity {
                details: "En el menú principal".into(),
                state: String::new(),
                large_image: Some("launcher_icon".into()),
                large_text: None,
                small_image: None,
                small_text: None,
                start_timestamp: Some(now_ts()),
                party_size: None,
            });
        }
    }
}

/// Reglas para aceptar un cambio de nombre que llega del mod. Pura, para probarla sin Tauri.
pub fn rename_is_allowed(name: &str, instance_running: bool, active_is_offline: bool) -> bool {
    is_valid_minecraft_username(name) && instance_running && active_is_offline
}

/// Solo avisa a la interfaz: el cambio real lo confirma el jugador y lo hace el frontend.
async fn handle_rename_request(
    app: &AppHandle,
    running_instances: &Arc<Mutex<Vec<RunningInstance>>>,
    profile_id: &str,
    name: &str,
) {
    let instance_running = running_instances
        .lock()
        .await
        .iter()
        .any(|i| i.profile_id == profile_id);
    let active_is_offline = active_account_is_offline(app).await;
    if !rename_is_allowed(name, instance_running, active_is_offline) {
        eprintln!(
            "Petición de cambio de nombre rechazada (instancia, cuenta o nombre no válidos)."
        );
        return;
    }
    let payload = serde_json::json!({ "id": profile_id, "name": name });
    if let Err(e) = app.emit("rename-request", payload) {
        eprintln!("No se pudo avisar a la interfaz del cambio de nombre: {e}");
    }
}

/// Lee las cuentas en un hilo de bloqueo: el almacén usa disco y el llavero del sistema.
async fn active_account_is_offline(app: &AppHandle) -> bool {
    let app = app.clone();
    match tokio::task::spawn_blocking(move || list_accounts(app)).await {
        Ok(Ok(store)) => store.active().is_some_and(|a| a.auth_flow == "offline"),
        Ok(Err(e)) => {
            eprintln!("No se pudieron leer las cuentas: {e}");
            false
        }
        Err(e) => {
            eprintln!("No se pudieron leer las cuentas: {e}");
            false
        }
    }
}

async fn ping_server(host: &str, port: u16) -> Option<(String, Vec<u8>)> {
    let mut stream = TcpStream::connect((host, port)).await.ok()?;
    let pong = craftping::tokio::ping(&mut stream, host, port).await.ok()?;
    let motd = pong
        .description
        .map(|d| extract_motd(&d))
        .unwrap_or_default();
    let favicon = pong.favicon.unwrap_or_default();
    Some((motd, favicon))
}

fn extract_motd(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Object(_) => {
            let mut out = String::new();
            if let Some(t) = value.get("text").and_then(|t| t.as_str()) {
                out.push_str(t);
            }
            if let Some(extra) = value.get("extra").and_then(|e| e.as_array()) {
                for part in extra {
                    out.push_str(&extract_motd(part));
                }
            }
            out
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::rename_is_allowed;

    #[test]
    fn cambio_de_nombre_solo_con_instancia_en_marcha_y_cuenta_offline() {
        assert!(rename_is_allowed("Steve_2", true, true));
        assert!(rename_is_allowed("abc", true, true));
        assert!(rename_is_allowed(&"a".repeat(16), true, true));

        assert!(
            !rename_is_allowed("Steve_2", false, true),
            "instancia parada"
        );
        assert!(
            !rename_is_allowed("Steve_2", true, false),
            "cuenta premium activa"
        );
    }

    #[test]
    fn rechaza_nombres_fuera_de_la_regla() {
        let aceptados_por_la_regla = ["Steve", "a_b_c", "ABC123"];
        for name in aceptados_por_la_regla {
            assert!(rename_is_allowed(name, true, true), "{name}");
        }
        let invalidos = [
            "",
            "ab",
            "a-b-c",
            "con espacio",
            "../../x",
            "ñandu",
            "Steve\n",
            "Steve.x",
        ];
        for name in invalidos {
            assert!(!rename_is_allowed(name, true, true), "{name:?}");
        }
        assert!(!rename_is_allowed(&"a".repeat(17), true, true));
    }
}
