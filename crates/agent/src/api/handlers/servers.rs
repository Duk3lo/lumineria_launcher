use super::super::state::AppState;
use super::super::utils::EnvFile;
use crate::runtime::{self, RuntimeError};
use protocol::ServerEvent;
use tokio::sync::mpsc;

pub(crate) async fn list_servers(state: &AppState, tx: &mpsc::UnboundedSender<ServerEvent>) {
    match crate::docker::discovery::discover(&state.root).await {
        Ok(list) => {
            let _ = tx.send(ServerEvent::Servers { servers: list });
        }
        Err(e) => {
            let _ = tx.send(ServerEvent::Error {
                message: format!("no pude listar servidores: {e}"),
            });
        }
    }
}

pub(crate) async fn stop_server(tx: &mpsc::UnboundedSender<ServerEvent>, id: String) {
    let tx = tx.clone();
    tokio::spawn(async move {
        run_action(&tx, &id, runtime::stop(&id).await);
    });
}

pub(crate) async fn kill_server(tx: &mpsc::UnboundedSender<ServerEvent>, id: String) {
    let tx = tx.clone();
    tokio::spawn(async move {
        run_action(&tx, &id, runtime::kill(&id).await);
    });
}

pub(crate) async fn sync_mods(tx: &mpsc::UnboundedSender<ServerEvent>, id: String) {
    let tx = tx.clone();
    tokio::spawn(async move {
        run_action(&tx, &id, runtime::restart(&id).await);
    });
}

pub(crate) async fn start_stack(_state: &AppState, tx: &mpsc::UnboundedSender<ServerEvent>) {
    let tx = tx.clone();
    tokio::spawn(async move {
        run_action(
            &tx,
            "stack",
            runtime::run_stack_script("start-podman.sh").await,
        );
    });
}

pub(crate) async fn stop_stack(_state: &AppState, tx: &mpsc::UnboundedSender<ServerEvent>) {
    let tx = tx.clone();
    tokio::spawn(async move {
        run_action(
            &tx,
            "stack",
            runtime::run_stack_script("stop-podman.sh").await,
        );
    });
}

pub(crate) async fn restart_stack(_state: &AppState, tx: &mpsc::UnboundedSender<ServerEvent>) {
    let tx = tx.clone();
    tokio::spawn(async move {
        run_action(
            &tx,
            "stack",
            runtime::run_stack_script("restart-podman.sh").await,
        );
    });
}

async fn read_server_type(root: &std::path::Path, id: &str) -> Option<String> {
    let data = tokio::fs::read_to_string(root.join(id).join("server.env"))
        .await
        .ok()?;
    EnvFile::parse(&data).get("SERVER_TYPE").map(str::to_string)
}

/// Antes de arrancar o reiniciar: ajusta `velocity.toml` y sincroniza los
/// plugins si el tipo de servidor los descarga directamente. `verbo` completa
/// el aviso de error ("arrancar", "reiniciar").
async fn prepare_before_run(
    root: &std::path::Path,
    id: &str,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    verbo: &str,
) {
    let Some(server_type) = read_server_type(root, id).await else {
        return;
    };
    if server_type == "velocity" {
        patch_velocity_config(root, id, tx).await;
    }
    if crate::installer::plugin_downloader::uses_direct_plugins(&server_type) {
        let dest_dir = root.join(id);
        if let Err(e) =
            crate::installer::plugin_downloader::sync_plugins(&server_type, &dest_dir, id, tx).await
        {
            let _ = tx.send(ServerEvent::PackwizLog {
                id: id.to_string(),
                line: format!("⚠️ No pude sincronizar plugins antes de {verbo}: {e}"),
            });
        }
    }
}

pub(crate) async fn start_server(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
) {
    let tx = tx.clone();
    let root = state.root.clone();
    tokio::spawn(async move {
        prepare_before_run(&root, &id, &tx, "arrancar").await;
        run_action(&tx, &id, runtime::start(&id).await);
    });
}

pub(crate) async fn restart_server(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
) {
    let tx = tx.clone();
    let root = state.root.clone();
    tokio::spawn(async move {
        prepare_before_run(&root, &id, &tx, "reiniciar").await;
        run_action(&tx, &id, runtime::restart(&id).await);
    });
}

async fn patch_velocity_config(
    root: &std::path::Path,
    id: &str,
    tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let dest_dir = root.join(id);
    let env_data = tokio::fs::read_to_string(dest_dir.join("server.env"))
        .await
        .unwrap_or_default();
    let env = EnvFile::parse(&env_data);
    let port: u16 = env
        .get("SERVER_PORT")
        .and_then(|v| v.parse().ok())
        .unwrap_or(25577);
    let motd = env
        .get("SERVER_MOTD")
        .filter(|v| !v.is_empty())
        .map(str::to_string);

    if let Err(e) =
        crate::installer::config::patch_velocity_toml(&dest_dir, port, motd.as_deref()).await
    {
        let _ = tx.send(ServerEvent::PackwizLog {
            id: id.to_string(),
            line: format!("⚠️ No pude ajustar velocity.toml: {e}"),
        });
    }
}

pub(crate) async fn set_motd(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    motd: String,
) {
    let tx_clone = tx.clone();
    let root_clone = state.root.clone();
    tokio::spawn(async move {
        let dest_dir = root_clone.join(&id);

        if let Err(e) =
            crate::installer::config::update_env_key(&dest_dir, "SERVER_MOTD", &motd).await
        {
            let _ = tx_clone.send(ServerEvent::Error {
                message: format!("No pude guardar el MOTD: {e}"),
            });
            return;
        }

        let server_type = read_server_type(&root_clone, &id).await.unwrap_or_default();

        if server_type == "velocity" {
            let _ = tx_clone.send(ServerEvent::Ack {
                ok: true,
                message: Some(
                    "MOTD guardado. Se aplica en velocity.toml al iniciar/reiniciar el proxy."
                        .into(),
                ),
            });
            return;
        }

        let props_path = dest_dir.join("server.properties");
        if let Ok(content) = tokio::fs::read_to_string(&props_path).await {
            let mut found = false;
            let new_lines: Vec<String> = content
                .lines()
                .map(|line| {
                    if line.starts_with("motd=") {
                        found = true;
                        format!("motd={motd}")
                    } else {
                        line.to_string()
                    }
                })
                .collect();
            let mut new_content = new_lines.join("\n") + "\n";
            if !found {
                new_content.push_str(&format!("motd={motd}\n"));
            }
            let _ = tokio::fs::write(&props_path, new_content).await;
        }

        let _ = tx_clone.send(ServerEvent::Ack {
            ok: true,
            message: Some("MOTD guardado en server.properties. Se aplica al reiniciar.".into()),
        });
    });
}

pub(crate) async fn set_port(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    port: u16,
) {
    let tx_clone = tx.clone();
    let root_clone = state.root.clone();
    tokio::spawn(async move {
        let dest_dir = root_clone.join(&id);

        if let Err(e) =
            crate::installer::config::update_env_key(&dest_dir, "SERVER_PORT", &port.to_string())
                .await
        {
            let _ = tx_clone.send(ServerEvent::Error {
                message: format!("No pude guardar el puerto: {e}"),
            });
            return;
        }

        let notice = crate::docker::discovery::port_notice(&root_clone, &id, port);
        let server_type = read_server_type(&root_clone, &id).await.unwrap_or_default();

        if server_type == "velocity" {
            let _ = tx_clone.send(ServerEvent::Ack {
                ok: true,
                message: Some(format!(
                    "Puerto guardado. Se aplica al reiniciar el proxy.{notice}"
                )),
            });
            return;
        }

        let props_path = dest_dir.join("server.properties");
        let content = match tokio::fs::read_to_string(&props_path).await {
            Ok(content) => Some(content),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => {
                let _ = tx_clone.send(ServerEvent::Error {
                    message: format!(
                        "Puerto guardado en server.env, pero no pude leer server.properties: {e}"
                    ),
                });
                return;
            }
        };
        if let Some(content) = content {
            let mut found_port = false;
            let mut found_query = false;
            let new_lines: Vec<String> = content
                .lines()
                .map(|line| {
                    if line.starts_with("server-port=") {
                        found_port = true;
                        format!("server-port={port}")
                    } else if line.starts_with("query.port=") {
                        found_query = true;
                        format!("query.port={port}")
                    } else {
                        line.to_string()
                    }
                })
                .collect();
            let mut new_content = new_lines.join("\n") + "\n";
            if !found_port {
                new_content.push_str(&format!("server-port={port}\n"));
            }
            if !found_query {
                new_content.push_str(&format!("query.port={port}\n"));
            }
            if let Err(e) = tokio::fs::write(&props_path, new_content).await {
                let _ = tx_clone.send(ServerEvent::Error {
                    message: format!("Puerto guardado en server.env, pero no pude actualizar server.properties: {e}"),
                });
                return;
            }
        }

        let _ = tx_clone.send(ServerEvent::Ack {
            ok: true,
            message: Some(format!(
                "Puerto guardado. Se aplica al reiniciar el servidor.{notice}"
            )),
        });
    });
}

pub(crate) fn run_action(
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: &str,
    result: Result<(), RuntimeError>,
) {
    let event = match result {
        Ok(()) => ServerEvent::Ack {
            ok: true,
            message: None,
        },
        Err(e) => e.to_event(&format!("{id}: ")),
    };
    let _ = tx.send(event);
}

#[tokio::test]
async fn guardar_puerto_repetido_avisa_y_aplica() {
    use crate::publisher::PublishTarget;
    let root = tempfile::tempdir().unwrap();
    for (id, port) in [("uno", 25565), ("dos", 25566)] {
        let dir = root.path().join(id);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("server.env"), format!("SERVER_PORT={port}\n")).unwrap();
        std::fs::write(
            dir.join("server.properties"),
            format!("server-port={port}\n"),
        )
        .unwrap();
    }
    let state = AppState {
        root: root.path().to_owned().into(),
        publish_target: tokio::sync::RwLock::new(PublishTarget::LocalFs {
            base_path: root.path().to_owned(),
            web_root: root.path().join("web"),
        })
        .into(),
        local_web_root: root.path().join("web").into(),
        domain: Default::default(),
        token: Default::default(),
        busy: Default::default(),
        activity: tokio::sync::broadcast::channel(2).0,
    };
    let (tx, mut rx) = mpsc::unbounded_channel();
    set_port(&state, &tx, "dos".into(), 25565).await;
    drop(tx);
    assert!(
        matches!(rx.recv().await,Some(ServerEvent::Ack{ok:true,message:Some(text)}) if text.contains("uno"))
    );
    assert_eq!(
        crate::docker::discovery::port_peers(root.path(), "uno", 25565).unwrap(),
        ["dos"]
    );
    assert!(
        std::fs::read_to_string(root.path().join("dos/server.properties"))
            .unwrap()
            .contains("server-port=25565")
    );
}
