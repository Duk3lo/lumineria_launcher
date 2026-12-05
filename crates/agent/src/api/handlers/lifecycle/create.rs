use crate::api::state::{with_busy_guard, AppState};
use crate::installer::{config, installer, plugin_downloader};
use crate::runtime;
use anyhow::Result;
use protocol::{ServerConfigParams, ServerEvent};
use tokio::fs;
use tokio::sync::mpsc;

pub(crate) async fn create_server(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    cfg: ServerConfigParams,
) {
    let tx_clone = tx.clone();
    let root_clone = state.root.clone();
    let busy_clone = state.busy.clone();
    let tx_for_guard = tx.clone();
    tokio::spawn(async move {
        with_busy_guard(busy_clone, "install".to_string(), &tx_for_guard, async move {
        if let Err(e) = runtime::require(cfg.runtime) {
            let _ = tx_clone.send(e.to_event(""));
            return;
        }
        let dest_dir = root_clone.join(&id);
        if dest_dir.exists() {
            let _ = tx_clone.send(ServerEvent::Error {
                message: format!(
                    "❌ Ya existe un servidor con el id '{}'. Elige otro nombre.",
                    id
                ),
            });
            return;
        }

        let pack_only = cfg.runtime == protocol::RuntimeKind::PackOnly;
        let port_taken = !pack_only && crate::docker::discovery::is_port_registered(&root_clone, cfg.port)
            .unwrap_or(false);

        if port_taken {
            let _ = tx_clone.send(ServerEvent::Error {
                message: format!(
                    "❌ El puerto {} ya está en uso por otro servidor (esté corriendo o no). Elige otro.",
                    cfg.port
                ),
            });
            return;
        }

        if let Err(e) = fs::create_dir_all(&dest_dir).await {
            let _ = tx_clone.send(ServerEvent::Error {
                message: format!("No se pudo crear directorio: {e}"),
            });
            return;
        }
        let client = crate::api::utils::http_client();
        let _ = tx_clone.send(ServerEvent::InstallProgress {
            id: id.clone(),
            step: "Iniciando instalación".into(),
            percentage: 5,
        });

        if config::write_server_env(&dest_dir, &cfg).await.is_err() {
            let _ = tx_clone.send(ServerEvent::Error {
                message: "Error al escribir configuraciones locales.".into(),
            });
            return;
        }

        if pack_only {
            let build = cfg.loader_version.clone().unwrap_or_default();
            let saved = config::update_env_key(&dest_dir, "ENGINE_BUILD", &build).await;
            let event = match saved {
                Ok(()) => ServerEvent::Ack {
                    ok: true,
                    message: Some("Pack creado: añade mods y publícalo".into()),
                },
                Err(e) => ServerEvent::Error {
                    message: format!("No se pudo guardar el pack: {e}"),
                },
            };
            let _ = tx_clone.send(event);
            return;
        }

        if cfg.server_type != "velocity"
            && config::write_server_properties(&dest_dir, &cfg).await.is_err()
        {
            let _ = tx_clone.send(ServerEvent::Error {
                message: "Error al escribir configuraciones locales.".into(),
            });
            return;
        }

        let _ = tokio::fs::write(dest_dir.join("eula.txt"), "eula=true\n").await;
        let java_major = runtime::java_major(&cfg.server_type, &cfg.mc_version);
        let mut engine_build_id: Option<String> = None;

let result: Result<()> = match cfg.server_type.as_str() {
    "paper" | "velocity" | "folia" => installer::install_papermc(
        client,
        &cfg.server_type,
        &cfg.mc_version,
        &dest_dir,
        &id,
        &tx_clone,
        &cfg.min_ram,
        &cfg.max_ram,
    )
    .await
    .map(|(_, build_number)| {
        engine_build_id = Some(build_number);
    }),
    "fabric" => {
        let loader = cfg.loader_version.clone().unwrap_or_default();
        engine_build_id = Some(loader.clone());
        installer::install_fabric(
            client, &cfg.mc_version, &loader, &dest_dir, &id, &tx_clone,
            &cfg.min_ram, &cfg.max_ram, java_major,
        ).await
    }
    "neoforge" => {
        let loader = cfg.loader_version.clone().unwrap_or_default();
        engine_build_id = Some(loader.clone());
        let url = format!("https://maven.neoforged.net/releases/net/neoforged/neoforge/{0}/neoforge-{0}-installer.jar", loader);
        installer::install_mod_installer(
            &url, &format!("neoforge-{}-installer.jar", loader), &dest_dir, &id, &tx_clone,
            &cfg.min_ram, &cfg.max_ram, java_major,
        ).await
    }
    "forge" => {
        let loader = cfg.loader_version.clone().unwrap_or_default();
        engine_build_id = Some(loader.clone());
        let url = format!("https://maven.minecraftforge.net/net/minecraftforge/forge/{0}/forge-{0}-installer.jar", loader);
        installer::install_mod_installer(
            &url, &format!("forge-{}-installer.jar", loader), &dest_dir, &id, &tx_clone,
            &cfg.min_ram, &cfg.max_ram, java_major,
        ).await
    }
    _ => Ok(()),
};
        if let Err(e) = result {
            let _ = tokio::fs::remove_dir_all(&dest_dir).await;
            let event = match e.downcast_ref::<runtime::RuntimeError>() {
                Some(runtime::RuntimeError::Unavailable) => runtime::error_event(&e, ""),
                _ => ServerEvent::Error {
                    message: format!("Error de instalación: {e}. Se limpiaron los archivos parciales, podés reintentar con el mismo nombre."),
                },
            };
            let _ = tx_clone.send(event);
            return;
        }

        if let Some(build) = &engine_build_id {
            let _ = config::update_env_key(&dest_dir, "ENGINE_BUILD", build).await;
        }

if plugin_downloader::uses_direct_plugins(&cfg.server_type) {
    let _ = plugin_downloader::sync_plugins(&cfg.server_type, &dest_dir, &id, &tx_clone).await;
}

        let _ = tx_clone.send(ServerEvent::InstallProgress {
            id: id.clone(),
            step: "Preparando el servidor".into(),
            percentage: 90,
        });
        match runtime::prepare(&id, &dest_dir, &cfg.server_type, &cfg.mc_version).await {
            Ok(()) => {
                let _ = tx_clone.send(ServerEvent::Ack {
                    ok: true,
                    message: Some("Instalado exitosamente".into()),
                });
            }
            Err(e) => {
                let _ = tx_clone.send(e.to_event("Error: "));
            }
        }
        }).await;
    });
}
