use std::sync::Arc;
use tokio::sync::Mutex;

use crate::discord;

#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Visibility {
    Off,
    Basic,
    #[default]
    Detailed,
}

#[derive(Debug, Clone, Default)]
pub struct RunningInstance {
    pub profile_id: String,
    pub bridge_id: String,
    pub visibility: Visibility,
    pub version: String,
    pub inferred: Option<&'static str>,
    pub share_server: bool,
    pub query_server: bool,
    pub generation: u64,
    pub network_count: Option<u64>,
    pub title: String,
    pub loader_name: String,
    pub launched_at: i64,
    pub players_online: Option<i32>,
    pub max_players: Option<i32>,
    pub server_name: Option<String>,
    pub server_icon: Option<String>,
    pub game: Option<GameStatus>,
}

/// Dónde está el jugador, según el mod.
#[derive(Debug, Clone, PartialEq)]
pub struct GameStatus {
    pub mode: GameMode,
    pub dimension: Option<String>,
    pub players_online: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameMode {
    Menu,
    Login,
    Singleplayer,
    Multiplayer,
}

/// Línea de estado de Discord. El nombre de la dimensión viene de fuera: se recorta y solo se usa su ruta.
pub fn game_state_line(game: &GameStatus) -> String {
    let place = || match game.dimension.as_deref() {
        Some("minecraft:overworld") => "En el Overworld".into(),
        None => "Explorando el mundo".to_string(),
        Some("minecraft:the_nether") => "En el Nether".to_string(),
        Some("minecraft:the_end") => "En el End".to_string(),
        Some(other) => {
            let path = other.rsplit(':').next().unwrap_or(other);
            let name: String = path.replace(['_', '/'], " ").chars().take(40).collect();
            format!("En {name}")
        }
    };
    match game.mode {
        GameMode::Menu => "En el menú principal".to_string(),
        GameMode::Login => "Iniciando sesión".to_string(),
        GameMode::Singleplayer => format!("{} · un jugador", place()),
        GameMode::Multiplayer if game.players_online > 1 => {
            format!("{} · {} conectados", place(), game.players_online)
        }
        GameMode::Multiplayer => format!("{} · en el servidor", place()),
    }
}

fn vanilla_event(line: &str) -> Option<&'static str> {
    let (prefix, text) = line.split_once("/INFO]: ")?;
    if prefix.ends_with("[Render thread") || prefix.ends_with("[Client thread") {
        if text.starts_with("Connecting to ") {
            return Some("Conectando al servidor");
        }
        if text.starts_with("Starting integrated minecraft server") {
            return Some("Un jugador");
        }
        if text.starts_with("Resizing Chunk Sections")
            || text.starts_with("Loaded ") && text.ends_with(" advancements")
        {
            return Some("Multijugador");
        }
        if text.starts_with("Disconnected from server")
            || text.starts_with("Lost connection")
            || text.starts_with("Failed to connect")
            || text.starts_with("Stopping!")
        {
            return Some("Jugando");
        }
    }
    if prefix.ends_with("[Server thread") {
        if text.starts_with("Starting integrated minecraft server") {
            return Some("Un jugador");
        }
        if text == "Stopping server" {
            return Some("En el menú principal");
        }
    }
    None
}

pub async fn observe_log(
    instances: &Arc<Mutex<Vec<RunningInstance>>>,
    discord: &discord::DiscordHandle,
    bridge: &str,
    line: &str,
) {
    let Some(event) = vanilla_event(line) else {
        return;
    };
    let mut list = instances.lock().await;
    let Some(active) = list
        .iter_mut()
        .find(|i| i.bridge_id == bridge && i.visibility == Visibility::Detailed)
    else {
        return;
    };
    let connecting = event == "Conectando al servidor";
    if event == "Multijugador" {
        if active.inferred != Some("Conectando al servidor") {
            return;
        }
    } else {
        if active.game.is_some() && !active.share_server {
            return;
        }
        active.clear_server();
        if connecting && active.share_server {
            if let Some((name, address)) = line
                .split_once("/INFO]: Connecting to ")
                .and_then(|(_, v)| public_server(v))
            {
                active.server_name = Some(name);
                if active.query_server {
                    let instances = instances.clone();
                    let discord = discord.clone();
                    let bridge = bridge.to_owned();
                    let generation = active.generation;
                    tokio::spawn(async move {
                        let current = |i: &RunningInstance| {
                            i.bridge_id == bridge && i.generation == generation
                        };
                        loop {
                            if !instances.lock().await.iter().any(current) {
                                break;
                            }
                            let result = status(&address).await;
                            let changed = {
                                let mut list = instances.lock().await;
                                let Some(instance) = list.iter_mut().find(|i| current(i)) else {
                                    break;
                                };
                                instance.apply_status(result)
                            };
                            if changed {
                                refresh_discord_presence(&instances, &discord).await;
                            }
                            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                        }
                    });
                }
            }
        }
    }
    active.inferred = Some(event);
    drop(list);
    refresh_discord_presence(instances, discord).await;
}

pub async fn update_game_status(
    running_instances: &Arc<Mutex<Vec<RunningInstance>>>,
    discord: &discord::DiscordHandle,
    profile_id: &str,
    game: GameStatus,
) {
    {
        let mut instances = running_instances.lock().await;
        let Some(instance) = instances.iter_mut().find(|i| i.profile_id == profile_id) else {
            return;
        };
        if instance.visibility != Visibility::Detailed || instance.game.as_ref() == Some(&game) {
            return;
        }
        if matches!(game.mode, GameMode::Menu | GameMode::Singleplayer) {
            instance.clear_server();
        }
        instance.game = Some(game);
    }
    refresh_discord_presence(running_instances, discord).await;
}

pub fn loader_presence_assets(loader_name: &str) -> (&'static str, String) {
    match loader_name.to_lowercase().as_str() {
        "neoforge" => ("neoforge", "NeoForge".to_string()),
        "forge" => ("forge", "Forge".to_string()),
        "fabric" => ("fabric", "Fabric".to_string()),
        "quilt" => ("quilt", "Quilt".to_string()),
        _ => ("vanilla", "Vanilla".to_string()),
    }
}

pub async fn register_instance(
    running_instances: &Arc<Mutex<Vec<RunningInstance>>>,
    discord: &discord::DiscordHandle,
    instance: RunningInstance,
) {
    {
        let mut instances = running_instances.lock().await;
        instances.retain(|i| i.profile_id != instance.profile_id);
        instances.push(instance);
    }
    refresh_discord_presence(running_instances, discord).await;
}

pub async fn unregister_instance(
    running_instances: &Arc<Mutex<Vec<RunningInstance>>>,
    discord: &discord::DiscordHandle,
    profile_id: &str,
) {
    {
        let mut instances = running_instances.lock().await;
        instances.retain(|i| i.profile_id != profile_id);
    }
    refresh_discord_presence(running_instances, discord).await;
}

pub async fn update_instance_status(
    running_instances: &Arc<Mutex<Vec<RunningInstance>>>,
    discord: &discord::DiscordHandle,
    profile_id: &str,
    players_online: i32,
    max_players: i32,
    server_name: Option<String>,
    server_icon: Option<String>,
) {
    {
        let mut instances = running_instances.lock().await;
        if let Some(instance) = instances.iter_mut().find(|i| i.profile_id == profile_id) {
            if !instance.share_server || instance.visibility != Visibility::Detailed {
                return;
            }
            instance.players_online = Some(players_online);
            instance.max_players = Some(max_players);
            instance.server_name = server_name;
            instance.server_icon = server_icon;
        }
    }
    refresh_discord_presence(running_instances, discord).await;
}

async fn refresh_discord_presence(
    running_instances: &Arc<Mutex<Vec<RunningInstance>>>,
    discord: &discord::DiscordHandle,
) {
    let active = {
        let instances = running_instances.lock().await;
        instances.last().cloned()
    };

    match active {
        Some(instance) if instance.visibility == Visibility::Off => {
            discord.send(discord::DiscordCommand::Clear)
        }
        Some(instance) => {
            let (loader_img, loader_text) = loader_presence_assets(&instance.loader_name);
            let party_size = match (instance.players_online, instance.max_players) {
                (Some(online), Some(max)) if max > 0 => Some((online, max)),
                _ => None,
            };
            let large_image = "launcher_icon".to_string();
            let large_text = format!("Lumineria - {}", instance.title);
            let small_image = instance
                .server_icon
                .clone()
                .unwrap_or_else(|| loader_img.to_string());
            let small_text = instance
                .server_name
                .clone()
                .unwrap_or_else(|| loader_text.clone());

            let mut state_text = instance
                .game
                .as_ref()
                .map(game_state_line)
                .unwrap_or_else(|| {
                    format!(
                        "{} · Minecraft {}",
                        instance.inferred.unwrap_or("Jugando"),
                        instance.version
                    )
                });

            let mut details = format!("Jugando {}", instance.title);
            if let Some(name) = instance.server_name.as_ref().filter(|_| {
                instance
                    .game
                    .as_ref()
                    .is_none_or(|g| g.mode == GameMode::Multiplayer)
            }) {
                let pending =
                    instance.game.is_none() && instance.inferred == Some("Conectando al servidor");
                details = if pending {
                    format!("Conectando a {name}")
                } else {
                    format!("Jugando en {name}")
                };
                if instance.game.is_none() {
                    state_text = format!("Minecraft {}", instance.version);
                }
                if let Some(n) = instance.network_count {
                    state_text.push_str(&format!(" · {n} en la red"));
                }
            }
            discord.send(discord::DiscordCommand::UpdateActivity {
                details,
                state: state_text,
                large_image: Some(large_image),
                large_text: Some(large_text),
                small_image: Some(small_image),
                small_text: Some(small_text),
                start_timestamp: Some(instance.launched_at),
                party_size,
            });
        }
        None => {
            discord.send(discord::DiscordCommand::UpdateActivity {
                details: "Navegando por el Launcher".into(),
                state: "Preparando su próxima aventura".into(),
                large_image: Some("launcher_icon".into()),
                large_text: Some("Lumineria Launcher".into()),
                small_image: None,
                small_text: None,
                start_timestamp: Some(discord::now_ts()),
                party_size: None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn separa_instancias_y_respeta_privacidad() {
        let (discord, events) = discord::test_channel();
        let running = Arc::new(Mutex::new(Vec::new()));
        let entry = |id: &str, visibility| RunningInstance {
            profile_id: id.into(),
            bridge_id: format!("puente-{id}"),
            visibility,
            ..Default::default()
        };
        register_instance(&running, &discord, entry("uno", Visibility::Basic)).await;
        register_instance(&running, &discord, entry("dos", Visibility::Off)).await;
        let _ = events.try_recv().unwrap();
        assert!(matches!(
            events.try_recv(),
            Ok(discord::DiscordCommand::Clear)
        ));
        let line = "[Render thread/INFO]: Connecting to privado, 25565";
        observe_log(&running, &discord, "puente-uno", line).await;
        observe_log(&running, &discord, "puente-dos", line).await;
        assert!(events.try_recv().is_err());
        register_instance(&running, &discord, entry("tres", Visibility::Detailed)).await;
        let _ = events.try_recv().unwrap();
        observe_log(&running, &discord, "ajeno", line).await;
        assert!(events.try_recv().is_err());
        update_game_status(
            &running,
            &discord,
            "tres",
            GameStatus {
                mode: GameMode::Menu,
                dimension: None,
                players_online: 0,
            },
        )
        .await;
        observe_log(&running, &discord, "puente-tres", line).await;
        assert!(
            matches!(events.try_recv(),Ok(discord::DiscordCommand::UpdateActivity{state,..}) if state=="En el menú principal")
        );
        assert!(events.try_recv().is_err());
        unregister_instance(&running, &discord, "tres").await;
        assert!(matches!(
            events.try_recv(),
            Ok(discord::DiscordCommand::Clear)
        ));
    }

    #[test]
    fn vanilla_ignora_chat_y_direcciones() {
        assert_eq!(
            vanilla_event("[19:00:00] [Render thread/INFO]: Connecting to secreto, 25565"),
            Some("Conectando al servidor")
        );
        assert_eq!(
            vanilla_event(
                "[Server thread/INFO]: Starting integrated minecraft server version 1.21"
            ),
            Some("Un jugador")
        );
        assert_eq!(
            vanilla_event("[Server thread/INFO]: Stopping server"),
            Some("En el menú principal")
        );
        assert_eq!(
            vanilla_event("[Render thread/INFO]: [CHAT] Connecting to ejemplo"),
            None
        );
        assert_eq!(vanilla_event("otro"), None);
    }

    fn line(mode: GameMode, dimension: Option<&str>, players_online: i32) -> String {
        game_state_line(&GameStatus {
            mode,
            dimension: dimension.map(str::to_string),
            players_online,
        })
    }

    #[test]
    fn describes_where_the_player_is() {
        assert_eq!(line(GameMode::Menu, None, 0), "En el menú principal");
        assert_eq!(
            line(GameMode::Multiplayer, Some("minecraft:the_nether"), 5),
            "En el Nether · 5 conectados"
        );
        assert_eq!(
            line(GameMode::Singleplayer, Some("aether:the_aether"), 0),
            "En the aether · un jugador"
        );
        let long = format!("mod:{}", "a".repeat(500));
        assert!(line(GameMode::Multiplayer, Some(&long), 1).len() < 80);
    }
}

#[tokio::test]
async fn hypixel_vanilla() {
    let (discord, events) = discord::test_channel();
    let list = Arc::new(Mutex::new(vec![RunningInstance {
        bridge_id: "a".into(),
        share_server: true,
        ..Default::default()
    }]));
    for line in [
        "Connecting to mc.hypixel.net, 25565",
        "Resizing Chunk Sections Command Buffer, capacity limit of 2",
    ] {
        observe_log(
            &list,
            &discord,
            "a",
            &format!("[Render thread/INFO]: {line}"),
        )
        .await;
    }
    assert!(
        matches!(events.try_iter().last(),Some(discord::DiscordCommand::UpdateActivity{details,..}) if details=="Jugando en Hypixel")
    );
    observe_log(
        &list,
        &discord,
        "a",
        "[Render thread/INFO]: Disconnected from server",
    )
    .await;
    assert!(list.lock().await[0].server_name.is_none());
}

impl RunningInstance {
    fn apply_status(&mut self, result: Option<(u64, Option<String>)>) -> bool {
        let (count, icon) = match result {
            Some((n, url)) => (Some(n), url),
            None => (None, None),
        };
        let changed = self.network_count != count || (self.server_icon.is_none() && icon.is_some());
        self.network_count = count;
        if self.server_icon.is_none() {
            self.server_icon = icon;
        }
        changed
    }
    fn clear_server(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.server_name = None;
        self.server_icon = None;
        self.network_count = None;
        self.players_online = None;
        self.max_players = None;
    }
}

fn public_server(value: &str) -> Option<(String, String)> {
    let (host, port) = value.split_once(", ")?;
    let port = port.parse::<u16>().ok()?;
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let (_, suffix) = host.rsplit_once('.')?;
    if port == 0
        || host.len() > 253
        || suffix.len() < 2
        || !suffix.bytes().all(|b| b.is_ascii_alphabetic())
        || matches!(
            suffix,
            "local"
                | "lan"
                | "internal"
                | "localhost"
                | "home"
                | "arpa"
                | "test"
                | "invalid"
                | "onion"
        )
        || host.split('.').any(|s| {
            s.is_empty()
                || s.len() > 63
                || s.starts_with('-')
                || s.ends_with('-')
                || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return None;
    }
    let name = if host == "hypixel.net" || host.ends_with(".hypixel.net") {
        "Hypixel".into()
    } else {
        host.chars().take(90).collect()
    };
    Some((name, format!("{host}:{port}")))
}

async fn status(address: &str) -> Option<(u64, Option<String>)> {
    let host = address.strip_suffix(":25565").unwrap_or(address);
    if let Ok((count, icon)) =
        fetch_status(&format!("https://api.mcstatus.io/v2/status/java/{host}")).await
    {
        return Some((
            count,
            icon.then(|| format!("https://api.mcstatus.io/v2/icon/{host}")),
        ));
    }
    if host != "mc.hypixel.net" && host != "hypixel.net" {
        return None;
    }
    let (count, icon) = fetch_status("https://api.mcsrvstat.us/3/mc.hypixel.net")
        .await
        .ok()?;
    Some((
        count,
        icon.then(|| "https://api.mcsrvstat.us/icon/mc.hypixel.net".into()),
    ))
}
async fn fetch_status(url: &str) -> Result<(u64, bool), ()> {
    let response = crate::net::http_client()
        .get(url)
        .header("User-Agent", "Lumineria Launcher")
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
        .map_err(|_| ())?
        .error_for_status()
        .map_err(|_| ())?;
    let data: serde_json::Value = response.json().await.map_err(|_| ())?;
    parse_status(&data).ok_or(())
}
fn parse_status(data: &serde_json::Value) -> Option<(u64, bool)> {
    if data["online"] != true {
        return None;
    }
    Some((
        data["players"]["online"].as_u64()?,
        data["icon"]
            .as_str()
            .is_some_and(|s| s.starts_with("data:image/png;base64,")),
    ))
}
#[test]
fn servidor_privado_y_estado() {
    for input in [
        "localhost, 25565",
        "192.168.1.1, 25565",
        "casa.local, 25565",
        "[::1], 25565",
    ] {
        assert!(public_server(input).is_none());
    }
    assert_eq!(
        public_server("play.ejemplo.com, 25566").unwrap().1,
        "play.ejemplo.com:25566"
    );
    assert_eq!(
        parse_status(&serde_json::json!({"online":true,"players":{"online":25}})),
        Some((25, false))
    );
    assert_eq!(parse_status(&serde_json::json!({"online":false})), None);
}

#[test]
fn cache_de_sesion() {
    let mut game = RunningInstance::default();
    assert!(game.apply_status(Some((5, Some("logo".into())))));
    assert!(!game.apply_status(Some((5, None))));
    assert!(game.apply_status(None));
    assert_eq!(game.server_icon.as_deref(), Some("logo"));
    game.clear_server();
    assert!(game.server_icon.is_none());
}
