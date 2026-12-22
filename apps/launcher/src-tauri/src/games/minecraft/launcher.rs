use crate::error::LauncherError;
use lumineria_common::catalog::{quick_play_args, PackServer};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{Emitter, State};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use crate::auth::models::AuthSession;
use crate::games::minecraft::arguments::extract_argument_list;
use crate::games::minecraft::assets::{assets_dir, ensure_assets};
use crate::games::minecraft::classpath::{build_classpath, ensure_libraries};
use crate::games::minecraft::version::load_merged_version;
use crate::net::HideConsoleExt;
use crate::presence::{register_instance, unregister_instance, RunningInstance};
use crate::AppState;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchOptions {
    pub profile_id: String,
    pub title: String,
    pub loader_name: String,
    pub instance_dir: String,
    pub version_id: String,
    pub java_path: String,
    pub ram_min_mb: u32,
    pub ram_max_mb: u32,
    pub extra_java_args: String,
    /// Servidor al que entrar directamente (Jugar ahora).
    #[serde(default)]
    pub server: Option<PackServer>,
    /// Versión de Minecraft, para elegir el formato de los argumentos de quick play.
    #[serde(default)]
    pub mc_version: String,
    #[serde(default)]
    pub presence: crate::presence::Visibility,
    #[serde(default)]
    pub share_server: bool,
    #[serde(default)]
    pub query_server: bool,
}

#[tauri::command]
pub async fn cancel_preparation(
    profile_id: String,
    state: State<'_, AppState>,
) -> Result<(), LauncherError> {
    let flags = state.preparing_cancel.lock().await;
    if let Some(flag) = flags.get(&profile_id) {
        flag.store(true, Ordering::SeqCst);
    }
    Ok(())
}

#[tauri::command]
pub async fn launch_minecraft(
    window: tauri::Window,
    options: LaunchOptions,
    auth: AuthSession,
    state: State<'_, AppState>,
) -> Result<(), LauncherError> {
    let cancel_flag = Arc::new(AtomicBool::new(false));
    state
        .preparing_cancel
        .lock()
        .await
        .insert(options.profile_id.clone(), cancel_flag.clone());

    macro_rules! bail_if_cancelled {
        () => {
            if cancel_flag.load(Ordering::SeqCst) {
                state
                    .preparing_cancel
                    .lock()
                    .await
                    .remove(&options.profile_id);
                return Err(LauncherError::Cancelled);
            }
        };
    }

    let instance_dir = PathBuf::from(&options.instance_dir);
    let version_json = load_merged_version(&instance_dir, &options.version_id).await?;

    bail_if_cancelled!();
    ensure_libraries(&instance_dir, &version_json, &cancel_flag).await?;

    bail_if_cancelled!();
    ensure_assets(Some(&window), &instance_dir, &version_json, &cancel_flag).await?;

    bail_if_cancelled!();

    tokio::fs::create_dir_all(instance_dir.join("natives"))
        .await
        .map_err(|e| e.to_string())?;

    let (mut command, bridge_id) = game_command(&options, &auth, &version_json, state.ipc_port)?;
    bail_if_cancelled!();
    let mut child = command
        .spawn()
        .map_err(|e| format!("No se pudo lanzar Java: {}", e))?;

    state
        .preparing_cancel
        .lock()
        .await
        .remove(&options.profile_id);

    let profile_id = options.profile_id.clone();
    let (tx, mut rx) = tokio::sync::oneshot::channel();
    state
        .running_processes
        .lock()
        .await
        .insert(profile_id.clone(), tx);

    register_instance(
        &state.running_instances,
        &state.discord,
        RunningInstance {
            profile_id: profile_id.clone(),
            title: options.title.clone(),
            visibility: options.presence,
            version: options.mc_version.clone(),
            share_server: options.share_server,
            query_server: options.query_server,
            bridge_id: bridge_id.clone(),
            loader_name: options.loader_name.clone(),
            launched_at: crate::discord::now_ts(),
            ..Default::default()
        },
    )
    .await;

    let _ = window.emit("game-started", serde_json::json!({ "id": profile_id }));

    if let Some(stdout) = child.stdout.take() {
        let window_out = window.clone();
        let instances = state.running_instances.clone();
        let discord = state.discord.clone();
        let pid = profile_id.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                crate::presence::observe_log(&instances, &discord, &bridge_id, &line).await;
                let _ = window_out.emit("game-log", serde_json::json!({ "id": pid, "line": line }));
            }
        });
    }

    if let Some(stderr) = child.stderr.take() {
        let window_err = window.clone();
        let pid = profile_id.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let _ = window_err.emit("game-log", serde_json::json!({ "id": pid, "line": line }));
            }
        });
    }

    let window_exit = window.clone();
    let profile_id_exit = profile_id.clone();
    let state_ref = state.running_processes.clone();
    let running_instances_ref = state.running_instances.clone();
    let discord_ref = state.discord.clone();

    tokio::spawn(async move {
        tokio::select! {
            status = child.wait() => {
                if let Ok(st) = status {
                    if !st.success() {
                        let _ = window_exit.emit("game-exit-error", &format!("Minecraft cerró con error: {st}"));
                    }
                }
            },
            _ = &mut rx => {
                let _ = child.kill().await;
            }
        }

        state_ref.lock().await.remove(&profile_id_exit);
        unregister_instance(&running_instances_ref, &discord_ref, &profile_id_exit).await;
        let _ = window_exit.emit("game-stopped", serde_json::json!({ "id": profile_id_exit }));
    });

    Ok(())
}

fn game_command(
    options: &LaunchOptions,
    auth: &AuthSession,
    version_json: &serde_json::Value,
    ipc_port: u16,
) -> Result<(Command, String), LauncherError> {
    let instance_dir = PathBuf::from(&options.instance_dir);
    let classpath = build_classpath(&instance_dir, version_json)?;
    let main_class = version_json["mainClass"]
        .as_str()
        .ok_or("mainClass no encontrado")?
        .to_string();
    let classpath_separator = if cfg!(target_os = "windows") {
        ";"
    } else {
        ":"
    };

    let mut vars = HashMap::new();
    vars.insert("auth_player_name".into(), auth.username.clone());
    vars.insert("version_name".into(), options.version_id.clone());
    vars.insert(
        "game_directory".into(),
        instance_dir.to_string_lossy().to_string(),
    );
    vars.insert(
        "assets_root".into(),
        assets_dir(&instance_dir).to_string_lossy().to_string(),
    );
    vars.insert(
        "assets_index_name".into(),
        version_json["assetIndex"]["id"]
            .as_str()
            .unwrap_or("legacy")
            .to_string(),
    );
    vars.insert("auth_uuid".into(), auth.uuid.clone());
    vars.insert("auth_access_token".into(), auth.access_token.clone());
    vars.insert("clientid".into(), "0".into());
    vars.insert("auth_xuid".into(), "0".into());
    vars.insert("user_type".into(), auth.user_type.clone());
    vars.insert("version_type".into(), "release".into());
    vars.insert(
        "natives_directory".into(),
        instance_dir.join("natives").to_string_lossy().to_string(),
    );
    vars.insert("launcher_name".into(), "LumineriaLauncher".into());
    vars.insert("launcher_version".into(), "1.0.0".into());
    vars.insert("classpath".into(), classpath);
    vars.insert(
        "classpath_separator".into(),
        classpath_separator.to_string(),
    );
    vars.insert(
        "library_directory".into(),
        instance_dir.join("libraries").to_string_lossy().to_string(),
    );

    let jvm_args: Vec<String> = extract_argument_list(&version_json["arguments"]["jvm"], &vars)
        .into_iter()
        .filter(|arg| !arg.starts_with("--sun-misc-unsafe-memory-access"))
        .collect();
    let mut game_args = extract_argument_list(&version_json["arguments"]["game"], &vars);
    if let Some(server) = &options.server {
        match quick_play_args(&options.mc_version, server) {
            Some(extra) => game_args.extend(extra),
            None => eprintln!("Servidor del pack no válido, se ignora la conexión automática."),
        }
    }

    let mut command = Command::new(&options.java_path);
    command.current_dir(&instance_dir);
    command.env("LUMINERIA_IPC_PORT", ipc_port.to_string());
    // El mod devuelve este identificador opaco, válido solo para este proceso.
    let bridge_id = hex::encode(rand::random::<[u8; 16]>());
    command.env("LUMINERIA_PROFILE_ID", &bridge_id);
    command.arg(format!("-Xms{}M", options.ram_min_mb));
    command.arg(format!("-Xmx{}M", options.ram_max_mb));

    for a in options.extra_java_args.split_whitespace() {
        command.arg(a);
    }
    for a in jvm_args {
        command.arg(a);
    }
    command.arg(&main_class);
    for a in game_args {
        command.arg(a);
    }

    command.stdout(Stdio::piped());
    command.stderr(Stdio::piped());
    command.hide_console();

    Ok((command, bridge_id))
}

#[cfg(all(test, target_os = "linux"))]
#[tokio::test]
#[ignore = "Requiere escritorio Linux, red e instalaciones desechables de Forge y NeoForge"]
async fn matriz_arranque_real() {
    use crate::games::minecraft::{fabric::ensure_fabric_profile, vanilla::ensure_vanilla_version};
    let root = PathBuf::from(std::env::var("LUM_TEST_DIR").unwrap())
        .canonicalize()
        .unwrap();
    assert!(root.starts_with("/tmp") && root.join(".lumineria-test").is_file());
    let mut failed = vec![];
    for (id, version, loader) in [
        ("vanilla", "1.21.1", ""),
        ("fabric20", "1.20.1", "0.16.14"),
        ("fabric21", "1.21.1", "0.19.5"),
        ("forge", "1.20.1", "1.20.1-forge-47.4.21"),
        ("neo", "1.21.1", "neoforge-21.1.267"),
    ] {
        if std::env::var("LUM_TEST_ONLY").is_ok_and(|list| !list.split(',').any(|item| item == id))
        {
            continue;
        }
        for attempt in 1..=2 {
            eprintln!("Preparando {id} · intento {attempt}");
            let result: Result<(), LauncherError> = async {
                let dir = root.join("instances").join(id);
                let path = dir.display().to_string();
                ensure_vanilla_version(path.clone(), version.into()).await?;
                let version_id = if id.starts_with("fabric") {
                    ensure_fabric_profile(path.clone(), version.into(), loader.into()).await?
                } else if loader.is_empty() {
                    version.to_string()
                } else {
                    loader.to_string()
                };
                let manifest = load_merged_version(&dir, &version_id).await?;
                let java = crate::java::manifest_java(&manifest, version)?;
                let cancel = Arc::new(AtomicBool::new(false));
                ensure_libraries(&dir, &manifest, &cancel).await?;
                ensure_assets(None, &dir, &manifest, &cancel).await?;
                std::fs::create_dir_all(dir.join("natives"))?;
                let options = LaunchOptions {
                    profile_id: id.into(),
                    title: id.into(),
                    loader_name: id.into(),
                    instance_dir: path,
                    version_id,
                    java_path: format!("/usr/lib/jvm/java-{java}-openjdk/bin/java"),
                    ram_min_mb: 256,
                    ram_max_mb: 2048,
                    extra_java_args: "-Duser.language=es".into(),
                    server: None,
                    mc_version: version.into(),
                    presence: Default::default(),
                    share_server: false,
                    query_server: false,
                };
                let auth = crate::auth::offline::offline_login("PruebaLocal".into())?;
                let (mut command, _) = game_command(&options, &auth, &manifest, 0)?;
                let log = root.join(format!("{id}-{attempt}.log"));
                let file = std::fs::File::create(&log)?;
                let mut child = command
                    .stdout(file.try_clone()?)
                    .stderr(file)
                    .kill_on_drop(true)
                    .spawn()?;
                let mut ready = false;
                for _ in 0..150 {
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    if let Some(status) = child.try_wait()? {
                        return Err(format!("Java terminó con {status}").into());
                    }
                    let text = std::fs::read_to_string(&log)?;
                    if text.contains("textures/atlas/blocks.png")
                        || text.contains("textures/atlas/particles.png")
                    {
                        tokio::time::sleep(std::time::Duration::from_secs(4)).await;
                        ready = child.try_wait()?.is_none();
                        break;
                    }
                }
                if child.try_wait()?.is_none() {
                    child.kill().await?;
                }
                if !ready {
                    return Err("No se confirmó la carga gráfica.".to_string().into());
                }
                Ok(())
            }
            .await;
            if let Err(e) = result {
                eprintln!("Falló {id}: {e}");
                failed.push(id);
                break;
            }
            eprintln!("Carga gráfica confirmada {id} · {attempt}");
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}
