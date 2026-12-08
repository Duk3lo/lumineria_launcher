use crate::core::dropped_jars;
use crate::core::state::AppState;
use crate::error::ManagerError;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use protocol::{ClientRequest, ServerConfigParams};
use tauri::State;

pub async fn send(state: &State<'_, AppState>, request: ClientRequest) -> Result<(), ManagerError> {
    let guard = state.connection.lock().await;
    match guard.as_ref() {
        Some(conn) => conn.send(request),
        None => Err(ManagerError::NotConnected),
    }
}

#[tauri::command]
pub async fn list_servers(state: State<'_, AppState>) -> Result<(), ManagerError> {
    send(&state, ClientRequest::ListServers).await
}

#[tauri::command]
pub async fn set_publish_config_remote(
    state: State<'_, AppState>,
    ssh_host: Option<String>,
    remote_base: String,
    domain: String,
    github_repo: Option<String>,
    github_token: Option<String>,
) -> Result<(), ManagerError> {
    send(
        &state,
        ClientRequest::SetPublishConfig {
            ssh_host,
            remote_base,
            domain,
            github_repo,
            github_token,
        },
    )
    .await
}

#[tauri::command]
pub async fn get_publish_config_remote(state: State<'_, AppState>) -> Result<(), ManagerError> {
    send(&state, ClientRequest::GetPublishConfig).await
}

#[tauri::command]
pub async fn set_studio_remote(
    state: State<'_, AppState>,
    studio: serde_json::Value,
    logo: Option<serde_json::Value>,
    cover: Option<serde_json::Value>,
) -> Result<(), ManagerError> {
    let studio = serde_json::from_value(studio)?;
    let logo = logo.map(serde_json::from_value).transpose()?;
    let cover = cover.map(serde_json::from_value).transpose()?;
    send(
        &state,
        ClientRequest::SetStudio {
            studio,
            logo,
            cover,
        },
    )
    .await
}

#[tauri::command]
pub async fn get_studio_remote(state: State<'_, AppState>) -> Result<(), ManagerError> {
    send(&state, ClientRequest::GetStudio).await
}

#[tauri::command]
pub async fn start_server(state: State<'_, AppState>, id: String) -> Result<(), ManagerError> {
    send(&state, ClientRequest::StartServer { id }).await
}

#[tauri::command]
pub async fn stop_server(state: State<'_, AppState>, id: String) -> Result<(), ManagerError> {
    send(&state, ClientRequest::StopServer { id }).await
}

#[tauri::command]
pub async fn kill_server(state: State<'_, AppState>, id: String) -> Result<(), ManagerError> {
    send(&state, ClientRequest::KillServer { id }).await
}

#[tauri::command]
pub async fn restart_server(state: State<'_, AppState>, id: String) -> Result<(), ManagerError> {
    send(&state, ClientRequest::RestartServer { id }).await
}

#[tauri::command]
pub async fn sync_mods(state: State<'_, AppState>, id: String) -> Result<(), ManagerError> {
    send(&state, ClientRequest::SyncMods { id }).await
}

#[tauri::command]
pub async fn subscribe_logs(state: State<'_, AppState>, id: String) -> Result<(), ManagerError> {
    send(&state, ClientRequest::SubscribeLogs { id }).await
}

#[tauri::command]
pub async fn unsubscribe_logs(state: State<'_, AppState>, id: String) -> Result<(), ManagerError> {
    send(&state, ClientRequest::UnsubscribeLogs { id }).await
}

#[tauri::command]
pub async fn add_mod_packwiz(
    state: tauri::State<'_, AppState>,
    id: String,
    query: String,
    category: String,
) -> Result<(), ManagerError> {
    send(
        &state,
        ClientRequest::AddModPackwiz {
            id,
            query,
            category,
        },
    )
    .await
}

#[tauri::command]
pub async fn remove_mod_packwiz(
    state: tauri::State<'_, AppState>,
    id: String,
    query: String,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::RemoveModPackwiz { id, query }).await
}

#[tauri::command]
pub async fn publish_packwiz(
    state: tauri::State<'_, AppState>,
    id: String,
    pack_key: String,
    image: Option<protocol::PackwizImage>,
    featured: Option<bool>,
    server: Option<protocol::PackServerUpdate>,
) -> Result<(), ManagerError> {
    send(
        &state,
        ClientRequest::PublishPackwiz {
            id,
            pack_key,
            image,
            featured,
            server: server.unwrap_or_default(),
        },
    )
    .await
}

#[tauri::command]
pub async fn add_datapack(
    state: tauri::State<'_, AppState>,
    id: String,
    project_id: String,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::AddDatapack { id, project_id }).await
}

#[tauri::command]
pub async fn import_modpack(
    state: tauri::State<'_, AppState>,
    id: String,
    project_id: String,
    version_id: String,
) -> Result<(), ManagerError> {
    send(
        &state,
        ClientRequest::ImportModpack {
            id,
            project_id,
            version_id,
        },
    )
    .await
}

#[tauri::command]
pub async fn verify_packwiz_dependencies(
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::VerifyPackwizDependencies { id }).await
}

#[tauri::command]
pub async fn list_packwiz_mods(
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::ListPackwizMods { id }).await
}

#[tauri::command]
pub async fn unpublish_packwiz(
    state: tauri::State<'_, AppState>,
    id: String,
    pack_key: String,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::UnpublishPackwiz { id, pack_key }).await
}

#[tauri::command]
pub async fn list_packwiz_files(
    state: tauri::State<'_, AppState>,
    id: String,
    scope: protocol::FileScope,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::ListPackwizFiles { id, scope }).await
}

#[tauri::command]
pub async fn move_packwiz_file(
    state: tauri::State<'_, AppState>,
    id: String,
    from: String,
    to: String,
    scope: protocol::FileScope,
) -> Result<(), ManagerError> {
    send(
        &state,
        ClientRequest::MoveFile {
            id,
            from,
            to,
            scope,
        },
    )
    .await
}

#[tauri::command]
pub async fn read_packwiz_file(
    state: tauri::State<'_, AppState>,
    id: String,
    path: String,
    scope: protocol::FileScope,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::ReadFile { id, path, scope }).await
}

#[tauri::command]
pub async fn write_packwiz_file(
    state: tauri::State<'_, AppState>,
    id: String,
    path: String,
    content: String,
    scope: protocol::FileScope,
) -> Result<(), ManagerError> {
    send(
        &state,
        ClientRequest::WriteFile {
            id,
            path,
            content,
            scope,
        },
    )
    .await
}

#[tauri::command]
pub async fn delete_packwiz_file(
    state: tauri::State<'_, AppState>,
    id: String,
    path: String,
    scope: protocol::FileScope,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::DeleteFile { id, path, scope }).await
}

#[tauri::command]
pub async fn create_packwiz_directory(
    state: tauri::State<'_, AppState>,
    id: String,
    path: String,
    scope: protocol::FileScope,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::CreateDirectory { id, path, scope }).await
}

#[tauri::command]
pub async fn upload_mod_packwiz(
    state: tauri::State<'_, AppState>,
    id: String,
    filename: String,
    data_base64: String,
    folder: String,
    scope: protocol::FileScope,
) -> Result<(), ManagerError> {
    send(
        &state,
        ClientRequest::UploadModPackwiz {
            id,
            filename,
            data_base64,
            folder,
            scope,
        },
    )
    .await
}

/// Sube al pack los `.jar` y archivos de configuración arrastrados. Se leen todos antes de enviar ninguno,
/// así un archivo inválido no deja la subida a medias.
#[tauri::command]
pub async fn upload_dropped_jars(
    state: State<'_, AppState>,
    id: String,
    paths: Vec<String>,
    folder: String,
) -> Result<(), ManagerError> {
    let dropped = dropped_jars::take_dropped(&state, &paths)?;
    let mut jars = Vec::with_capacity(dropped.len());
    for path in &dropped {
        let (filename, bytes) = dropped_jars::read_dropped(path).await?;
        jars.push((filename, STANDARD.encode(bytes)));
    }
    for (filename, data_base64) in jars {
        send(
            &state,
            ClientRequest::UploadModPackwiz {
                id: id.clone(),
                filename,
                data_base64,
                folder: folder.clone(),
                scope: protocol::FileScope::Packwiz,
            },
        )
        .await?;
    }
    Ok(())
}

#[tauri::command]
pub async fn change_packwiz_mod_side(
    state: tauri::State<'_, AppState>,
    id: String,
    toml_path: String,
    side: String,
) -> Result<(), ManagerError> {
    send(
        &state,
        ClientRequest::ChangePackwizModSide {
            id,
            toml_path,
            side,
        },
    )
    .await
}

#[tauri::command]
pub async fn list_velocity_plugins(
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::ListVelocityPlugins { id }).await
}

#[tauri::command]
pub async fn set_motd(
    state: State<'_, AppState>,
    id: String,
    motd: String,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::SetMotd { id, motd }).await
}

#[tauri::command]
pub async fn set_port(
    state: State<'_, AppState>,
    id: String,
    port: u16,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::SetPort { id, port }).await
}

#[tauri::command]
pub async fn upload_server_icon(
    state: State<'_, AppState>,
    id: String,
    data_base64: String,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::UploadServerIcon { id, data_base64 }).await
}

#[tauri::command]
pub async fn add_velocity_plugin(
    state: tauri::State<'_, AppState>,
    id: String,
    source: protocol::PluginSource,
    value: String,
) -> Result<(), ManagerError> {
    send(
        &state,
        ClientRequest::AddVelocityPlugin { id, source, value },
    )
    .await
}

#[tauri::command]
pub async fn remove_velocity_plugin(
    state: tauri::State<'_, AppState>,
    id: String,
    source: protocol::PluginSource,
    value: String,
) -> Result<(), ManagerError> {
    send(
        &state,
        ClientRequest::RemoveVelocityPlugin { id, source, value },
    )
    .await
}

#[tauri::command]
pub async fn sync_velocity_plugins(
    state: State<'_, AppState>,
    id: String,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::SyncVelocityPlugins { id }).await
}

#[tauri::command]
pub async fn set_velocity_mc_version_hint(
    state: tauri::State<'_, AppState>,
    id: String,
    mc_version: Option<String>,
) -> Result<(), ManagerError> {
    send(
        &state,
        ClientRequest::SetVelocityMcVersionHint { id, mc_version },
    )
    .await
}

#[tauri::command]
pub async fn update_server(
    state: State<'_, AppState>,
    id: String,
    loader_version: Option<String>,
    update_mods: bool,
    update_engine: bool,
    force: bool,
) -> Result<(), ManagerError> {
    send(
        &state,
        ClientRequest::UpdateServer {
            id,
            loader_version,
            update_mods,
            update_engine,
            force,
        },
    )
    .await
}

#[tauri::command]
pub async fn create_server(
    state: State<'_, AppState>,
    id: String,
    config: ServerConfigParams,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::CreateServer { id, config }).await
}

#[tauri::command]
pub async fn auto_update_server(
    state: State<'_, AppState>,
    id: String,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::AutoUpdateServer { id }).await
}

#[tauri::command]
pub async fn recreate_container(
    state: State<'_, AppState>,
    id: String,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::RecreateContainer { id }).await
}

#[tauri::command]
pub async fn delete_server(state: State<'_, AppState>, id: String) -> Result<(), ManagerError> {
    send(&state, ClientRequest::DeleteServer { id }).await
}

#[tauri::command]
pub async fn sync_pack_to_server(
    state: State<'_, AppState>,
    id: String,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::SyncPackToServer { id }).await
}

#[tauri::command]
pub async fn send_console_command(
    state: State<'_, AppState>,
    id: String,
    command: String,
) -> Result<(), ManagerError> {
    send(&state, ClientRequest::SendConsoleCommand { id, command }).await
}

#[tauri::command]
pub async fn list_trash(state: State<'_, AppState>) -> Result<(), ManagerError> {
    send(&state, ClientRequest::ListTrash).await
}

#[tauri::command]
pub async fn restore_trash(state: State<'_, AppState>, id: String) -> Result<(), ManagerError> {
    send(&state, ClientRequest::RestoreTrash { id }).await
}

#[tauri::command]
pub async fn empty_trash(state: State<'_, AppState>) -> Result<(), ManagerError> {
    send(&state, ClientRequest::EmptyTrash).await
}

#[tauri::command]
pub async fn delete_trash_item(state: State<'_, AppState>, id: String) -> Result<(), ManagerError> {
    send(&state, ClientRequest::DeleteTrashItem { id }).await
}

#[tauri::command]
pub async fn open_folder_in_os(path: String) -> Result<(), ManagerError> {
    let canonical = std::fs::canonicalize(&path)
        .map_err(|_| ManagerError::InvalidInput("La carpeta indicada no existe.".into()))?;
    if !canonical.is_dir() {
        return Err(ManagerError::InvalidInput(
            "La ruta indicada no es una carpeta.".into(),
        ));
    }

    #[cfg(target_os = "windows")]
    let command = "explorer";
    #[cfg(target_os = "linux")]
    let command = "xdg-open";
    #[cfg(target_os = "macos")]
    let command = "open";

    std::process::Command::new(command)
        .arg(&canonical)
        .spawn()?;
    Ok(())
}
