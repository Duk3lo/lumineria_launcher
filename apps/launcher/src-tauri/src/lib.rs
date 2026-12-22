mod appearance;
mod auth;
mod config;
mod discord;
mod downloader;
mod error;
mod games;
mod gpu;
mod hashutil;
mod instance;
mod ipc;
mod java;
mod net;
mod pathguard;
mod presence;
mod settings;
use std::collections::HashMap;
use std::sync::Arc;
use tauri::Manager;
use tokio::sync::Mutex;
pub struct AppState {
    pub running_processes: Arc<Mutex<HashMap<String, tokio::sync::oneshot::Sender<()>>>>,
    pub running_instances: Arc<Mutex<Vec<presence::RunningInstance>>>,
    pub discord: discord::DiscordHandle,
    pub ipc_port: u16,
    pub preparing_cancel: Arc<Mutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>>>,
    pub ms_login_generation: std::sync::atomic::AtomicU64,
}
#[cfg(debug_assertions)]
fn prevent_default() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri_plugin_prevent_default::Builder::new().build()
}
#[cfg(not(debug_assertions))]
fn prevent_default() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri_plugin_prevent_default::Builder::new().build()
}
#[tauri::command]
fn get_default_path(app: tauri::AppHandle) -> String {
    pathguard::app_base_dir(&app).to_string_lossy().to_string()
}
#[tauri::command]
async fn ensure_dir(app: tauri::AppHandle, path: String) -> Result<(), String> {
    let path = pathguard::ensure_within_str(&path, &pathguard::allowed_roots(&app))?;
    tokio::fs::create_dir_all(&path)
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn open_folder(app: tauri::AppHandle, path: String) -> Result<(), String> {
    let path = pathguard::ensure_within_str(&path, &pathguard::allowed_roots(&app))?;
    // Solo carpetas: abrir un fichero lanzaría su manejador por defecto
    // (p. ej. ejecutar un .jar o un .desktop).
    if !path.is_dir() {
        return Err(format!("No es una carpeta: {}", path.display()));
    }
    open::that(path).map_err(|e| e.to_string())
}
#[tauri::command]
async fn kill_instance(
    profile_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let mut processes = state.running_processes.lock().await;
    if let Some(tx) = processes.remove(&profile_id) {
        let _ = tx.send(());
    }
    Ok(())
}
/// Instancias cuyo juego sigue abierto: la interfaz lo pregunta al abrirse en vez de suponerlo.
#[tauri::command]
async fn running_instance_ids(state: tauri::State<'_, AppState>) -> Result<Vec<String>, String> {
    Ok(state
        .running_processes
        .lock()
        .await
        .keys()
        .cloned()
        .collect())
}
/// Sale del launcher. Con `kill_games` cierra antes los juegos abiertos; si no, los deja vivos.
#[tauri::command]
async fn exit_app(
    kill_games: bool,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    if kill_games {
        let mut processes = state.running_processes.lock().await;
        for (_, tx) in processes.drain() {
            let _ = tx.send(());
        }
        drop(processes);
        // Margen para que cada tarea mate su proceso antes de salir.
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    }
    app.exit(0);
    Ok(())
}
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Solo en desarrollo: en release un `.env` del directorio de trabajo podría
    // redirigir el catálogo de modpacks (LUMINERIA_MODPACKS_API_URL).
    #[cfg(debug_assertions)]
    dotenvy::dotenv().ok();
    tauri::Builder::default()
        .plugin(prevent_default())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let discord_handle = discord::spawn_discord_worker();
            let discord_for_ipc = discord_handle.clone();
            let running_instances = Arc::new(Mutex::new(Vec::new()));
            let running_instances_for_ipc = running_instances.clone();
            let app_for_ipc = app.handle().clone();
            let ipc_port = tauri::async_runtime::block_on(async move {
                ipc::start_ipc_bridge(app_for_ipc, discord_for_ipc, running_instances_for_ipc).await
            })
            .expect("no se pudo iniciar el puente IPC local");
            discord_handle.send(discord::DiscordCommand::UpdateActivity {
                details: "En el launcher".into(),
                state: "Explorando modpacks".into(),
                large_image: Some("launcher_icon".into()),
                large_text: Some("Lumineria Launcher".into()),
                small_image: None,
                small_text: None,
                start_timestamp: Some(discord::now_ts()),
                party_size: None,
            });
            app.manage(AppState {
                running_processes: Arc::new(Mutex::new(HashMap::new())),
                running_instances,
                discord: discord_handle,
                ipc_port,
                preparing_cancel: Arc::new(Mutex::new(HashMap::new())),
                ms_login_generation: std::sync::atomic::AtomicU64::new(0),
            });
            Ok(())
        })
        // Con el juego abierto no se cierra a ciegas: la interfaz pregunta qué hacer.
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let abiertos = window
                    .state::<AppState>()
                    .running_processes
                    .try_lock()
                    .map(|p| p.len())
                    .unwrap_or(0);
                if abiertos > 0 {
                    api.prevent_close();
                    let _ = tauri::Emitter::emit(window, "close-blocked", abiertos);
                }
            }
        })
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .invoke_handler(tauri::generate_handler![
            get_default_path,
            ensure_dir,
            open_folder,
            appearance::minecraft_appearance,
            appearance::ely_skins,
            appearance::ely_texture,
            appearance::texture_png,
            instance::library::instance_library,
            instance::library::add_datapack,
            kill_instance,
            running_instance_ids,
            exit_app,
            // --- Java ---
            java::recommended_java,
            java::installed_java_major,
            java::verify_and_get_java,
            java::download_java_command,
            // --- Settings ---
            settings::load_settings,
            settings::save_settings,
            settings::get_system_ram_mb,
            // --- Downloader ---
            downloader::profile::ensure_launcher_profile,
            downloader::file::download_generic_file,
            downloader::jar::execute_jar,
            downloader::jar::check_version_installed,
            // --- Games / Minecraft ---
            games::minecraft::launcher::launch_minecraft,
            games::minecraft::vanilla::ensure_vanilla_version,
            games::minecraft::fabric::ensure_fabric_profile,
            games::minecraft::launcher::cancel_preparation,
            games::minecraft::loader::detect_installed_loader_version,
            games::minecraft::shaders::apply_shader_gpu_policy_command,
            // --- Auth ---
            auth::microsoft::ms_login_start,
            auth::microsoft::ms_login_poll,
            auth::microsoft::cancel_ms_login,
            auth::microsoft::ms_refresh_session,
            auth::microsoft_legacy::ms_legacy_login,
            auth::offline::offline_login,
            auth::session::list_accounts,
            auth::session::add_account,
            auth::session::remove_account,
            auth::session::set_active_account,
            auth::session::restore_accounts,
            // --- Instance ---
            instance::status::get_instance_status,
            instance::mods::list_mods,
            instance::batch::batch_content,
            instance::batch::import_jar,
            instance::mods::toggle_mod,
            instance::mods::list_resource_packs,
            instance::mods::toggle_resource_pack,
            instance::mods::remove_content,
            instance::mods::import_content,
            instance::mods::search_content,
            instance::mods::install_content,
            instance::reset::reset_instance_libraries,
            // --- Profiles ---
            instance::profiles::load_launcher_config,
            instance::profiles::save_launcher_config,
            instance::bridge::prepare_bridge,
            instance::profiles::load_profiles,
            instance::profiles::save_profile,
            instance::profiles::delete_profile,
            instance::profiles::delete_vanilla_version,
            instance::profiles::get_installed_vanilla_versions,
            instance::profiles::get_minecraft_default_path,
            instance::profiles::fetch_official_modpacks,
            instance::featured::fetch_featured_pack,
            instance::studio::fetch_studio,
            instance::studio::set_studio,
            instance::profiles::fetch_neoforge_versions,
            instance::profiles::fetch_forge_versions,
            instance::profiles::cleanup_old_version,
            instance::catalog_sync::sync_profiles_from_catalog,
            // --- Paquetes especiales ---
            instance::packwiz::sync_packwiz_modpack,
            // --- Red ---
            net::check_url_reachable,
            net::resolve_pack_url,
            instance::pack_mods::fetch_pack_mods,
            instance::pack_mods::fetch_pack_file_text,
            instance::pack_defaults::apply_pack_defaults,
            instance::user_mods::modrinth_search,
            instance::user_mods::list_user_mods,
            instance::user_mods::install_user_mod,
            instance::dependencies::ensure_mod_dependencies,
            instance::user_mods::remove_user_mod,
            instance::modpack::modrinth_search_modpacks,
            instance::modpack::install_modrinth_modpack,
            instance::modpack::import_modpack,
            instance::maintenance::maintain_pack,
            instance::maintenance::finish_pack,
            instance::export::preview_pack,
            instance::export::export_pack,
            instance::export::open_export_folder,
            // --- GPU ---
            gpu::gpu_tier_label,
            gpu::get_gpu_info,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
