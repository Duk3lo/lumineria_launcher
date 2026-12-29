mod commands;
mod core;
mod error;

use core::dropped_jars;
use core::state::AppState;
use tauri::{DragDropEvent, Emitter, Manager, WindowEvent};
use tokio::sync::Mutex;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(AppState {
            connection: Mutex::new(None),
            local_agent: Mutex::new(None),
            dropped_jars: std::sync::Mutex::new(Vec::new()),
        })
        // Tauri intercepta el arrastre desde el sistema: se recuerdan las rutas
        // soltadas (para leerlas luego) y se avisa al frontend.
        .on_window_event(|window, event| {
            // Aviso de «puedes soltar» y posición del cursor: el frontend resalta la zona de debajo.
            if let WindowEvent::DragDrop(drag) = event {
                let _ = match drag {
                    DragDropEvent::Enter { position, .. } | DragDropEvent::Over { position } => {
                        window.emit(dropped_jars::HOVER_EVENT, (true, position.x, position.y))
                    }
                    DragDropEvent::Drop { position, .. } => {
                        window.emit(dropped_jars::HOVER_EVENT, (false, position.x, position.y))
                    }
                    _ => window.emit(dropped_jars::HOVER_EVENT, (false, 0.0, 0.0)),
                };
            }
            if let WindowEvent::DragDrop(DragDropEvent::Drop { paths, position }) = event {
                let _ = window.emit(dropped_jars::DROP_AT_EVENT, (position.x, position.y));
                dropped_jars::remember_drop(&window.state::<AppState>(), paths);
                let shown: Vec<String> = paths
                    .iter()
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect();
                if let Err(e) = window.emit(dropped_jars::DROP_EVENT, shown) {
                    eprintln!("[arrastre] no pude avisar al frontend: {e}");
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            // --- Connection / Local Agent ---
            commands::update::update_manager,
            commands::connection::pick_folder,
            commands::connection::default_server_folder,
            commands::connection::start_local_agent,
            commands::connection::connect_agent,
            commands::connection::load_last_connection,
            commands::connection::save_last_connection,
            commands::connection::load_publish_config,
            commands::connection::save_publish_config,
            // --- Servers / Docker ---
            commands::servers::list_servers,
            commands::servers::start_server,
            commands::servers::stop_server,
            commands::servers::kill_server,
            commands::servers::restart_server,
            commands::servers::delete_server,
            commands::servers::recreate_container,
            commands::servers::create_server,
            commands::servers::change_project_mode,
            commands::servers::auto_update_server,
            commands::servers::sync_mods,
            commands::servers::open_folder_in_os,
            commands::servers::subscribe_logs,
            commands::servers::unsubscribe_logs,
            commands::servers::add_mod_packwiz,
            commands::servers::remove_mod_packwiz,
            commands::servers::upload_mod_packwiz,
            commands::servers::upload_dropped_jars,
            commands::servers::publish_packwiz,
            commands::servers::unpublish_packwiz,
            commands::servers::list_packwiz_mods,
            commands::modrinth::modrinth_search,
            commands::modrinth::modrinth_check_modpack,
            commands::servers::add_datapack,
            commands::servers::import_modpack,
            commands::servers::import_local_pack,
            commands::servers::verify_packwiz_dependencies,
            commands::servers::send_console_command,
            commands::servers::list_packwiz_files,
            commands::servers::read_packwiz_file,
            commands::servers::write_packwiz_file,
            commands::servers::delete_packwiz_file,
            commands::servers::move_packwiz_file,
            commands::servers::create_packwiz_directory,
            commands::servers::update_server,
            commands::servers::sync_pack_to_server,
            commands::servers::list_velocity_plugins,
            commands::servers::add_velocity_plugin,
            commands::servers::remove_velocity_plugin,
            commands::servers::set_velocity_mc_version_hint,
            commands::servers::sync_velocity_plugins,
            commands::servers::set_motd,
            commands::servers::set_port,
            commands::servers::upload_server_icon,
            commands::servers::set_publish_config_remote,
            commands::servers::get_publish_config_remote,
            commands::servers::export_project,
            commands::servers::save_project,
            commands::servers::share_pack,
            commands::servers::manage_invite,
            commands::servers::set_studio_remote,
            commands::servers::set_pack_featured,
            commands::servers::sync_published,
            commands::servers::get_studio_remote,
            commands::organization::studio_repositories,
            commands::organization::studio_session,
            commands::organization::studio_login,
            commands::organization::github_account,
            commands::organization::github_logout,
            commands::organization::github_repositories,
            commands::organization::github_renew,
            commands::organization::studio_assets,
            commands::organization::studio_asset_supported,
            commands::organization::studio_build,
            commands::organization::studio_import_asset,
            commands::servers::change_packwiz_mod_side,
            commands::servers::set_mod_website,
            commands::servers::list_trash,
            commands::servers::restore_trash,
            commands::servers::empty_trash,
            commands::servers::delete_trash_item,
            // --- Backups ---
            commands::backups::list_backups,
            commands::backups::create_backup,
            commands::backups::restore_backup,
            commands::backups::delete_backup,
            // --- Versions ---
            commands::versions::fetch_neoforge_versions,
            commands::versions::fetch_forge_versions,
            commands::versions::fetch_paper_project_versions,
        ])
        .build(tauri::generate_context!())
        .expect("error construyendo la app de Tauri")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                stop_local_agent(app);
            }
        });
}

/// Al salir no se deja el agente local huérfano.
fn stop_local_agent(app: &tauri::AppHandle) {
    use tauri::Manager;
    let state = app.state::<AppState>();
    let Ok(mut local_agent) = state.local_agent.try_lock() else {
        return;
    };
    if let Some(child) = local_agent.take() {
        if let Err(e) = child.kill() {
            eprintln!("[Agente Local] no pude terminar el agente al salir: {e}");
        }
    }
}
