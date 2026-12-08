mod backups;
mod console;
mod datapacks;
mod files;
mod icon;
mod lifecycle;
mod packwiz;
mod plugins;
mod servers;
mod settings;
mod studio;
mod trash;

use super::state::AppState;
use protocol::{ClientRequest, ServerEvent};
use std::collections::HashMap;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// Descripción de las peticiones que cambian algo; `None` para las de solo
/// lectura. Exhaustivo a propósito, como `request_server_id`.
pub(crate) fn change_label(request: &ClientRequest) -> Option<&'static str> {
    use ClientRequest as R;
    Some(match request {
        R::StartServer { .. } => "encender el servidor",
        R::StopServer { .. } => "apagar el servidor",
        R::KillServer { .. } => "forzar el apagado del servidor",
        R::RestartServer { .. } => "reiniciar el servidor",
        R::StartStack => "encender todos los servidores",
        R::StopStack => "apagar todos los servidores",
        R::RestartStack => "reiniciar todos los servidores",
        R::SetMotd { .. } => "cambiar el MOTD",
        R::SetPort { .. } => "cambiar el puerto",
        R::UploadServerIcon { .. } => "cambiar el icono",
        R::SendConsoleCommand { .. } => "enviar un comando de consola",
        R::CreateServer { .. } => "crear un servidor",
        R::DeleteServer { .. } => "borrar un servidor",
        R::RecreateContainer { .. } => "recrear el contenedor",
        R::UpdateServer { .. } | R::AutoUpdateServer { .. } => "actualizar el servidor",
        R::SyncMods { .. } | R::SyncPackToServer { .. } => "sincronizar los mods",
        R::AddModPackwiz { .. } | R::UploadModPackwiz { .. } => "añadir un mod",
        R::RemoveModPackwiz { .. } => "quitar un mod",
        R::AddDatapack { .. } => "añadir un datapack",
        R::ImportModpack { .. } => "importar un modpack",
        R::ChangePackwizModSide { .. } => "cambiar el lado de un mod",
        R::PublishPackwiz { .. } => "publicar el pack",
        R::UnpublishPackwiz { .. } => "retirar el pack",
        R::WriteFile { .. } => "guardar un archivo",
        R::DeleteFile { .. } => "borrar un archivo",
        R::MoveFile { .. } => "mover un archivo",
        R::CreateDirectory { .. } => "crear una carpeta",
        R::AddVelocityPlugin { .. }
        | R::RemoveVelocityPlugin { .. }
        | R::SetVelocityMcVersionHint { .. }
        | R::SyncVelocityPlugins { .. } => "cambiar plugins de Velocity",
        R::SetPublishConfig { .. } => "cambiar la publicación",
        R::SetStudio { .. } => "cambiar el estudio",
        R::RestoreTrash { .. } => "restaurar de la papelera",
        R::EmptyTrash => "vaciar la papelera",
        R::DeleteTrashItem { .. } => "borrar de la papelera",
        R::CreateBackup { .. } => "crear una copia del mundo",
        R::RestoreBackup { .. } => "restaurar una copia del mundo",
        R::DeleteBackup { .. } => "borrar una copia del mundo",
        R::VerifyPackwizDependencies { .. } => "verificar las dependencias del pack",
        R::Hello { .. }
        | R::ListServers
        | R::SubscribeLogs { .. }
        | R::UnsubscribeLogs { .. }
        | R::ListPackwizFiles { .. }
        | R::ListPackwizMods { .. }
        | R::ReadFile { .. }
        | R::ListVelocityPlugins { .. }
        | R::GetPublishConfig
        | R::GetStudio
        | R::ListTrash
        | R::ListBackups { .. } => return None,
    })
}

pub(crate) async fn handle_request(
    request: ClientRequest,
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    log_tasks: &mut HashMap<String, JoinHandle<()>>,
) {
    if let Some(id) = request_server_id(&request) {
        if let Err(e) = crate::validation::validate_server_id(id) {
            let _ = tx.send(ServerEvent::Error {
                message: e.to_string(),
            });
            return;
        }
    }

    match request {
        // El saludo ya se validó al abrir la conexión.
        ClientRequest::Hello { .. } => {}
        ClientRequest::ListServers => servers::list_servers(state, tx).await,
        ClientRequest::StartServer { id } => servers::start_server(state, tx, id).await,
        ClientRequest::StopServer { id } => servers::stop_server(tx, id).await,
        ClientRequest::KillServer { id } => servers::kill_server(tx, id).await,
        ClientRequest::RestartServer { id } => servers::restart_server(state, tx, id).await,
        ClientRequest::SyncMods { id } => servers::sync_mods(tx, id).await,
        ClientRequest::StartStack => servers::start_stack(state, tx).await,
        ClientRequest::StopStack => servers::stop_stack(state, tx).await,
        ClientRequest::RestartStack => servers::restart_stack(state, tx).await,

        ClientRequest::SubscribeLogs { id } => console::subscribe_logs(tx, log_tasks, id).await,
        ClientRequest::UnsubscribeLogs { id } => console::unsubscribe_logs(log_tasks, id),
        ClientRequest::SendConsoleCommand { id, command } => {
            console::send_console_command(state, tx, id, command).await
        }

        ClientRequest::CreateServer { id, config } => {
            lifecycle::create_server(state, tx, id, config).await
        }
        ClientRequest::AutoUpdateServer { id } => {
            lifecycle::auto_update_server(state, tx, id).await
        }
        ClientRequest::RecreateContainer { id } => {
            lifecycle::recreate_container(state, tx, id).await
        }
        ClientRequest::DeleteServer { id } => {
            lifecycle::delete_server(state, tx, log_tasks, id).await
        }
        ClientRequest::UpdateServer {
            id,
            loader_version,
            update_mods,
            update_engine,
            force,
        } => {
            lifecycle::update_server_request(
                state,
                tx,
                id,
                loader_version,
                update_mods,
                update_engine,
                force,
            )
            .await
        }

        ClientRequest::AddModPackwiz {
            id,
            query,
            category,
        } => packwiz::add_mod(state, tx, id, query, category).await,
        ClientRequest::RemoveModPackwiz { id, query } => {
            packwiz::remove_mod(state, tx, id, query).await
        }
        ClientRequest::AddDatapack { id, project_id } => {
            datapacks::add_datapack(state, tx, id, project_id).await
        }
        ClientRequest::ImportModpack {
            id,
            project_id,
            version_id,
        } => packwiz::import_modpack(state, tx, id, project_id, version_id).await,
        ClientRequest::UploadModPackwiz {
            id,
            filename,
            data_base64,
            folder,
            scope,
        } => packwiz::upload_mod(state, tx, id, filename, data_base64, folder, scope).await,
        ClientRequest::PublishPackwiz {
            id,
            pack_key,
            image,
            featured,
            server,
        } => packwiz::publish(state, tx, id, pack_key, image, featured, server).await,
        ClientRequest::UnpublishPackwiz { id, pack_key } => {
            packwiz::unpublish(state, tx, id, pack_key).await
        }
        ClientRequest::ListPackwizMods { id } => packwiz::list_mods(state, tx, id).await,
        ClientRequest::VerifyPackwizDependencies { id } => {
            packwiz::verify_dependencies(state, tx, id).await
        }

        ClientRequest::ListPackwizFiles { id, scope } => {
            files::list_files(state, tx, id, scope).await
        }
        ClientRequest::ReadFile { id, path, scope } => {
            files::read_file(state, tx, id, path, scope).await
        }
        ClientRequest::WriteFile {
            id,
            path,
            content,
            scope,
        } => files::write_file(state, tx, id, path, content, scope).await,
        ClientRequest::DeleteFile { id, path, scope } => {
            files::delete_file(state, tx, id, path, scope).await
        }

        ClientRequest::ListVelocityPlugins { id } => plugins::list_plugins(state, tx, id).await,
        ClientRequest::AddVelocityPlugin { id, source, value } => {
            plugins::add_plugin(state, tx, id, source, value).await
        }
        ClientRequest::RemoveVelocityPlugin { id, source, value } => {
            plugins::remove_plugin(state, tx, id, source, value).await
        }
        ClientRequest::SetVelocityMcVersionHint { id, mc_version } => {
            plugins::set_mc_version_hint(state, tx, id, mc_version).await
        }

        ClientRequest::CreateDirectory { id, path, scope } => {
            files::create_directory(state, tx, id, path, scope).await
        }
        ClientRequest::SyncVelocityPlugins { id } => plugins::sync_plugins_now(state, tx, id).await,
        ClientRequest::UploadServerIcon { id, data_base64 } => {
            icon::upload_server_icon(state, tx, id, data_base64).await
        }
        ClientRequest::SetMotd { id, motd } => servers::set_motd(state, tx, id, motd).await,
        ClientRequest::SetPort { id, port } => servers::set_port(state, tx, id, port).await,
        ClientRequest::SyncPackToServer { id } => packwiz::sync_to_server(state, tx, id).await,
        ClientRequest::SetPublishConfig {
            ssh_host,
            remote_base,
            domain,
            github_repo,
            github_token,
        } => {
            settings::set_publish_config(
                state,
                tx,
                settings::PublishInput {
                    ssh_host,
                    remote_base,
                    domain,
                    github_repo,
                    github_token,
                },
            )
            .await
        }
        ClientRequest::GetPublishConfig => settings::get_publish_config(state, tx).await,
        ClientRequest::SetStudio {
            studio,
            logo,
            cover,
        } => {
            studio::set_studio(state, tx, studio, logo, cover).await
        }
        ClientRequest::GetStudio => studio::get_studio(state, tx).await,
        ClientRequest::ChangePackwizModSide {
            id,
            toml_path,
            side,
        } => packwiz::change_mod_side(state, tx, id, toml_path, side).await,
        ClientRequest::MoveFile {
            id,
            from,
            to,
            scope,
        } => files::move_file(state, tx, id, from, to, scope).await,

        ClientRequest::ListTrash => trash::list_trash(state, tx).await,
        ClientRequest::RestoreTrash { id } => trash::restore_trash(state, tx, id).await,
        ClientRequest::EmptyTrash => trash::empty_trash(state, tx).await,
        ClientRequest::DeleteTrashItem { id } => trash::delete_trash_item(state, tx, id).await,

        ClientRequest::ListBackups { id } => backups::list_backups(state, tx, id).await,
        ClientRequest::CreateBackup { id, name } => {
            backups::create_backup(state, tx, id, name).await
        }
        ClientRequest::RestoreBackup { id, name } => {
            backups::restore_backup(state, tx, id, name).await
        }
        ClientRequest::DeleteBackup { id, name } => {
            backups::delete_backup(state, tx, id, name).await
        }
    }
}

/// Id de servidor que trae la petición, si trae alguno. El `match` es exhaustivo
/// a propósito: una variante nueva obliga a decidir si su id se valida.
pub(crate) fn request_server_id(request: &ClientRequest) -> Option<&str> {
    match request {
        ClientRequest::StartServer { id }
        | ClientRequest::SetMotd { id, .. }
        | ClientRequest::SetPort { id, .. }
        | ClientRequest::SyncVelocityPlugins { id }
        | ClientRequest::ListVelocityPlugins { id }
        | ClientRequest::AddVelocityPlugin { id, .. }
        | ClientRequest::RemoveVelocityPlugin { id, .. }
        | ClientRequest::SetVelocityMcVersionHint { id, .. }
        | ClientRequest::ListPackwizFiles { id, .. }
        | ClientRequest::SyncPackToServer { id }
        | ClientRequest::UpdateServer { id, .. }
        | ClientRequest::UploadServerIcon { id, .. }
        | ClientRequest::CreateDirectory { id, .. }
        | ClientRequest::ReadFile { id, .. }
        | ClientRequest::WriteFile { id, .. }
        | ClientRequest::DeleteFile { id, .. }
        | ClientRequest::MoveFile { id, .. }
        | ClientRequest::StopServer { id }
        | ClientRequest::KillServer { id }
        | ClientRequest::RestartServer { id }
        | ClientRequest::SyncMods { id }
        | ClientRequest::SubscribeLogs { id }
        | ClientRequest::UnsubscribeLogs { id }
        | ClientRequest::SendConsoleCommand { id, .. }
        | ClientRequest::CreateServer { id, .. }
        | ClientRequest::AutoUpdateServer { id }
        | ClientRequest::RecreateContainer { id }
        | ClientRequest::DeleteServer { id }
        | ClientRequest::AddModPackwiz { id, .. }
        | ClientRequest::RemoveModPackwiz { id, .. }
        | ClientRequest::AddDatapack { id, .. }
        | ClientRequest::ImportModpack { id, .. }
        | ClientRequest::UploadModPackwiz { id, .. }
        | ClientRequest::PublishPackwiz { id, .. }
        | ClientRequest::UnpublishPackwiz { id, .. }
        | ClientRequest::ListPackwizMods { id }
        | ClientRequest::VerifyPackwizDependencies { id }
        | ClientRequest::ChangePackwizModSide { id, .. }
        | ClientRequest::ListBackups { id }
        | ClientRequest::CreateBackup { id, .. }
        | ClientRequest::RestoreBackup { id, .. }
        | ClientRequest::DeleteBackup { id, .. } => Some(id),
        ClientRequest::ListServers
        | ClientRequest::StartStack
        | ClientRequest::StopStack
        | ClientRequest::RestartStack
        | ClientRequest::SetPublishConfig { .. }
        | ClientRequest::GetPublishConfig
        | ClientRequest::SetStudio { .. }
        | ClientRequest::GetStudio
        | ClientRequest::ListTrash
        | ClientRequest::EmptyTrash
        | ClientRequest::RestoreTrash { .. }
        | ClientRequest::DeleteTrashItem { .. }
        | ClientRequest::Hello { .. } => None,
    }
}
