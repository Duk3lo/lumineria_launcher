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
        let snapshot = if let Some(source)=cfg.source_pack.as_deref(){
            match snapshot_pack(&root_clone,source,&cfg).await {
                Ok(value)=>Some(value),
                Err(e)=>{let _=tx_clone.send(ServerEvent::Error{message:format!("No se pudo preparar el pack: {e:#}")});return;}
            }
        } else {None};

        if let Err(e) = fs::create_dir(&dest_dir).await {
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
            let saved:Result<()> = async {
                config::update_env_key(&dest_dir, "ENGINE_BUILD", &build).await?;
                new_pack(&dest_dir,&cfg.display_name,&cfg.server_type,&cfg.mc_version,&build).await
            }.await;
            let event = match saved {
                Ok(()) => ServerEvent::Ack {
                    ok: true,
                    message: Some("Pack creado: añade mods y publícalo".into()),
                },
                Err(e) => {
                    let cleanup=fs::remove_dir_all(&dest_dir).await.err().map(|e|format!(" No se pudo limpiar el proyecto: {e}")).unwrap_or_default();
                    ServerEvent::Error {message: format!("No se pudo guardar el pack: {e}.{cleanup}")}
                },
            };
            let _ = tx_clone.send(event);
            return;
        }

        if snapshot.is_none() && crate::installer::packwiz_db::is_client_loader(&cfg.server_type) {
            if let Err(e)=config::update_env_key(&dest_dir,"PROJECT_MODE","server").await {
                let _=tx_clone.send(ServerEvent::Error{message:format!("No se pudo guardar el tipo de instancia: {e}")});
                return;
            }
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
        let engine_build_id=match install_engine(&dest_dir,&cfg,&id,&tx_clone).await {
            Ok(build)=>build,
            Err(e)=>{
            let _ = tokio::fs::remove_dir_all(&dest_dir).await;
            let event = match e.downcast_ref::<runtime::RuntimeError>() {
                Some(runtime::RuntimeError::Unavailable) => runtime::error_event(&e, ""),
                _ => ServerEvent::Error {
                    message: format!("Error de instalación: {e}. Se limpiaron los archivos parciales, podés reintentar con el mismo nombre."),
                },
            };
            let _ = tx_clone.send(event);
            return;
        }};

        if let Some((staged,revision))=snapshot {
            let result:Result<()> = async {
                fs::rename(staged.path().join("packwiz"),dest_dir.join("packwiz")).await?;
                config::update_env_key(&dest_dir,"SOURCE_PACK",cfg.source_pack.as_deref().unwrap_or_default()).await?;
                config::update_env_key(&dest_dir,"PACK_REVISION",&revision).await?;
                installer::sync_server_mods(client,"packwiz/pack.toml",&dest_dir,&id,&tx_clone).await?;
                super::super::packwiz::remove_client_only_files(&dest_dir,&dest_dir.join("packwiz"),&id,&tx_clone).await;
                Ok(())
            }.await;
            if let Err(e)=result{
                let cleanup=fs::remove_dir_all(&dest_dir).await.err().map(|e|format!(" No se pudo limpiar la instalación: {e}")).unwrap_or_default();
                let _=tx_clone.send(ServerEvent::Error{message:format!("No se pudo instalar la copia del pack: {e:#}.{cleanup}")});
                return;
            }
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
                    message: Some(format!("Servidor creado.{}",crate::docker::discovery::port_notice(&root_clone,&id,cfg.port))),
                });
            }
            Err(e) => {
                let _ = tx_clone.send(e.to_event("Error: "));
            }
        }
        }).await;
    });
}

pub(super) async fn install_engine(
    dest_dir: &std::path::Path,
    cfg: &ServerConfigParams,
    id: &str,
    tx: &mpsc::UnboundedSender<ServerEvent>,
) -> Result<Option<String>> {
    let client = crate::api::utils::http_client();
    let java_major = runtime::java_major(&cfg.server_type, &cfg.mc_version);
    let mut engine_build_id: Option<String> = None;

    let result: Result<()> = match cfg.server_type.as_str() {
        "paper" | "velocity" | "folia" => installer::install_papermc(
            client,
            &cfg.server_type,
            &cfg.mc_version,
            dest_dir,
            id,
            tx,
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
                client,
                &cfg.mc_version,
                &loader,
                dest_dir,
                id,
                tx,
                &cfg.min_ram,
                &cfg.max_ram,
                java_major,
            )
            .await
        }
        "neoforge" => {
            let loader = cfg.loader_version.clone().unwrap_or_default();
            engine_build_id = Some(loader.clone());
            let url = format!("https://maven.neoforged.net/releases/net/neoforged/neoforge/{0}/neoforge-{0}-installer.jar", loader);
            installer::install_mod_installer(
                &url,
                &format!("neoforge-{}-installer.jar", loader),
                dest_dir,
                id,
                tx,
                &cfg.min_ram,
                &cfg.max_ram,
                java_major,
            )
            .await
        }
        "forge" => {
            let loader = cfg.loader_version.clone().unwrap_or_default();
            engine_build_id = Some(loader.clone());
            let url = format!("https://maven.minecraftforge.net/net/minecraftforge/forge/{0}/forge-{0}-installer.jar", loader);
            installer::install_mod_installer(
                &url,
                &format!("forge-{}-installer.jar", loader),
                dest_dir,
                id,
                tx,
                &cfg.min_ram,
                &cfg.max_ram,
                java_major,
            )
            .await
        }
        _ => Ok(()),
    };
    result?;
    Ok(engine_build_id)
}

pub(super) async fn new_pack(
    dir: &std::path::Path,
    title: &str,
    loader: &str,
    mc: &str,
    build: &str,
) -> Result<()> {
    anyhow::ensure!(
        matches!(loader, "fabric" | "forge" | "neoforge") && !build.is_empty() && !mc.is_empty(),
        "Revisá el cargador y su versión"
    );
    let pack = dir.join("packwiz");
    for folder in ["mods", "config", "resourcepacks", "shaderpacks"] {
        fs::create_dir_all(pack.join(folder)).await?;
    }
    let index = "hash-format = \"sha256\"\nfiles = []\n";
    let build = build.strip_prefix(&format!("{mc}-")).unwrap_or(build);
    let manifest = serde_json::json!({"name":title,"author":"Lumineria","version":"1.0.0","pack-format":"packwiz:1.1.0","index":{"file":"index.toml","hash-format":"sha256","hash":crate::own_mods::sha256_hex(index.as_bytes())},"versions":{"minecraft":mc,(loader):build}});
    fs::write(pack.join("index.toml"), index).await?;
    fs::write(pack.join("pack.toml"), toml::to_string(&manifest)?).await?;
    Ok(())
}

pub(super) async fn snapshot_pack(
    root: &std::path::Path,
    source: &str,
    cfg: &ServerConfigParams,
) -> Result<(tempfile::TempDir, String)> {
    use anyhow::ensure;
    crate::validation::validate_server_id(source).map_err(|e| anyhow::anyhow!("{e}"))?;
    let dir = root.join(source);
    ensure!(
        !dir.is_symlink() && !dir.join("server.env").is_symlink(),
        "Ruta del pack inválida"
    );
    let raw = fs::read_to_string(dir.join("server.env")).await?;
    let env = crate::api::utils::EnvFile::parse(&raw);
    ensure!(
        env.get("RUNTIME") == Some("pack_only") && cfg.runtime != protocol::RuntimeKind::PackOnly,
        "Elegí un pack independiente y un servidor de destino"
    );
    ensure!(
        matches!(cfg.server_type.as_str(), "fabric" | "forge" | "neoforge")
            && env.get("SERVER_TYPE") == Some(cfg.server_type.as_str())
            && env.get("MC_VERSION") == Some(cfg.mc_version.as_str())
            && cfg
                .loader_version
                .as_deref()
                .is_some_and(|v| !v.is_empty() && Some(v) == env.get("ENGINE_BUILD")),
        "El cargador o la versión cambiaron. Actualizá la lista."
    );
    let temp = tempfile::tempdir_in(root)?;
    let target = temp.path().join("packwiz");
    copy_pack(&dir.join("packwiz"), &target).await?;
    ensure!(
        target.join("pack.toml").is_file(),
        "Abrí Mods y prepará el pack antes de crear el servidor"
    );
    crate::system::packwiz::refresh(&target).await?;
    let revision = crate::own_mods::sha256_hex(&fs::read(target.join("pack.toml")).await?);
    Ok((temp, revision))
}

async fn copy_pack(src: &std::path::Path, dst: &std::path::Path) -> Result<()> {
    let mut pending = vec![(src.to_owned(), dst.to_owned())];
    while let Some((source, dest)) = pending.pop() {
        anyhow::ensure!(
            source.symlink_metadata()?.is_dir(),
            "La carpeta del pack no admite enlaces"
        );
        fs::create_dir(&dest).await?;
        let mut entries = fs::read_dir(source).await?;
        while let Some(entry) = entries.next_entry().await? {
            let name = entry.file_name();
            if name == ".git" || name == ".env" {
                continue;
            }
            let target = dest.join(name);
            let kind = entry.file_type().await?;
            if kind.is_dir() {
                pending.push((entry.path(), target));
            } else if kind.is_file() {
                fs::copy(entry.path(), target).await?;
            } else {
                anyhow::bail!("No se admiten enlaces ni archivos especiales en el pack")
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn servidores_independientes() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("packwiz");
    fs::create_dir_all(source.join("mods")).await.unwrap();
    fs::write(source.join("mods/a.toml"), "primera")
        .await
        .unwrap();
    for id in ["uno", "dos"] {
        copy_pack(&source, &root.path().join(id)).await.unwrap();
    }
    fs::write(root.path().join("uno/mods/a.toml"), "segunda")
        .await
        .unwrap();
    for id in ["packwiz", "dos"] {
        assert_eq!(
            fs::read_to_string(root.path().join(id).join("mods/a.toml"))
                .await
                .unwrap(),
            "primera"
        );
    }
}

#[tokio::test]
async fn pack_sin_servidor_conserva_version() {
    let root = tempfile::tempdir().unwrap();
    new_pack(root.path(), "Ejemplo", "forge", "1.20.1", "1.20.1-47.4.21")
        .await
        .unwrap();
    let pack: toml::Value = toml::from_str(
        &fs::read_to_string(root.path().join("packwiz/pack.toml"))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(pack["versions"]["forge"].as_str(), Some("47.4.21"));
    assert!(!root.path().join("server.properties").exists());
}
