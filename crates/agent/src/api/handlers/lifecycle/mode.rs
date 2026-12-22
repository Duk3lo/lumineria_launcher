use super::create::{install_engine, new_pack, snapshot_pack};
use crate::api::{
    state::{with_busy_guard, AppState},
    utils::{http_client, EnvFile},
};
use crate::installer::{config, installer, packwiz_db::is_client_loader};
use crate::runtime::{self, ServerRuntime, ServerSpec};
use anyhow::{ensure, Context, Result};
use protocol::{ProjectMode, RuntimeKind, ServerConfigParams, ServerEvent, ServerStatus};
use std::{io::Write, path::Path};
use tokio::{fs, sync::mpsc};

pub(crate) fn change_mode(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    mode: ProjectMode,
    cfg: Option<ServerConfigParams>,
) {
    let state = state.clone();
    let tx = tx.clone();
    tokio::spawn(async move {
        with_busy_guard(state.busy.clone(), id.clone(), &tx, async {
            let marker = format!("mode:{id}");
            state.busy.lock().await.insert(marker.clone());
            let event = match convert(&state.root, &id, mode, cfg, &tx).await {
                Ok(message) => ServerEvent::Ack {
                    ok: true,
                    message: Some(message),
                },
                Err(e) => ServerEvent::Error {
                    message: format!("No se pudo cambiar la instancia: {e:#}"),
                },
            };
            state.busy.lock().await.remove(&marker);
            let _ = tx.send(event);
        })
        .await;
    });
}

fn save_mode(dir: &Path, raw: &str, mode: ProjectMode, runtime: &str) -> Result<()> {
    let mut config = tempfile::NamedTempFile::new_in(dir)?;
    for line in raw.lines() {
        if !["RUNTIME=", "SAVED_RUNTIME=", "PROJECT_MODE="]
            .iter()
            .any(|k| line.trim_start().starts_with(k))
        {
            writeln!(config, "{line}")?;
        }
    }
    ensure!(
        matches!(runtime, "process" | "container"),
        "Motor de ejecución inválido"
    );
    if mode == ProjectMode::Pack {
        writeln!(config, "RUNTIME=\"pack_only\"\nSAVED_RUNTIME=\"{runtime}\"")?;
    } else {
        writeln!(config, "RUNTIME=\"{runtime}\"")?;
        writeln!(
            config,
            "PROJECT_MODE=\"{}\"",
            if mode == ProjectMode::Server {
                "server"
            } else {
                "both"
            }
        )?;
    }
    config.as_file().sync_all()?;
    config.persist(dir.join("server.env"))?;
    Ok(())
}

async fn convert(
    root: &Path,
    id: &str,
    mode: ProjectMode,
    cfg: Option<ServerConfigParams>,
    tx: &mpsc::UnboundedSender<ServerEvent>,
) -> Result<String> {
    let dir = root.join(id);
    let path = dir.join("server.env");
    ensure!(
        dir.symlink_metadata()?.is_dir()
            && path.symlink_metadata()?.is_file()
            && !dir.join("packwiz").is_symlink(),
        "Ruta de instancia inválida"
    );
    let raw = fs::read_to_string(&path).await?;
    let env = EnvFile::parse(&raw);
    let loader = env.get("SERVER_TYPE").unwrap_or_default();
    ensure!(
        is_client_loader(loader),
        "Solo Fabric, Forge y NeoForge admiten modpacks"
    );
    let current = env.get("RUNTIME").unwrap_or("container");
    let paused = current == "pack_only";
    let saved = env.get("SAVED_RUNTIME");
    if paused && saved.is_none() {
        ensure!(mode == ProjectMode::Both, "Primero añadí un servidor");
        let mut cfg = cfg.context("Elegí puerto, memoria y motor de ejecución")?;
        ensure!(
            cfg.source_pack.as_deref().is_none_or(|source| source == id),
            "El pack de origen debe ser la misma instancia"
        );
        cfg.display_name = env.get("SERVER_NAME").unwrap_or(id).to_owned();
        validate_install(&cfg)?;
        runtime::require(cfg.runtime)?;
        let _ = tx.send(ServerEvent::InstallProgress {
            id: id.into(),
            percentage: 5,
            step: "Preparando el servidor sin modificar el pack…".into(),
        });
        let (stage, _) = snapshot_pack(root, id, &cfg).await?;
        let temp = stage.path().join("engine");
        fs::create_dir(&temp).await?;
        fs::rename(stage.path().join("packwiz"), temp.join("packwiz")).await?;
        config::write_server_env(&temp, &cfg).await?;
        config::write_server_properties(&temp, &cfg).await?;
        fs::write(temp.join("eula.txt"), "eula=true\n").await?;
        let build = install_engine(&temp, &cfg, id, tx)
            .await?
            .context("Falta el cargador")?;
        config::update_env_key(&temp, "ENGINE_BUILD", &build).await?;
        let installed = fs::read_to_string(temp.join("server.env")).await?;
        installer::sync_server_mods(http_client(), "packwiz/pack.toml", &temp, id, tx).await?;
        super::super::packwiz::remove_client_only_files(&temp, &temp.join("packwiz"), id, tx).await;
        let _lock = runtime::lock_worlds()?;
        ensure!(
            fs::read_to_string(&path).await? == raw,
            "La configuración cambió durante la instalación"
        );
        ensure!(
            fs::read_to_string(temp.join("server.env")).await? == installed,
            "El pack intentó cambiar la configuración del servidor"
        );
        let kind = if cfg.runtime == RuntimeKind::Process {
            "process"
        } else {
            "container"
        };
        let runtime = runtime::for_dir(&temp).await?;
        let spec = ServerSpec {
            id,
            dir: &dir,
            java_major: runtime::java_major(loader, &cfg.mc_version),
        };
        commit_install(&temp, &dir, async {
            if let runtime::Runtime::Container(container) = &runtime {
                container.create_new(&spec).await?;
                if let Err(error) = save_mode(&dir, &installed, mode, kind) {
                    runtime
                        .remove(id)
                        .await
                        .context("No se pudo revertir el contenedor nuevo")?;
                    return Err(error);
                }
                Ok(())
            } else {
                runtime.prepare(&spec).await?;
                save_mode(&dir, &installed, mode, kind)
            }
        })
        .await?;
        return Ok(format!(
            "Servidor añadido a la instancia.{}",
            crate::docker::discovery::port_notice(root, id, cfg.port)
        ));
    }
    ensure!(
        cfg.is_none(),
        "La instancia ya tiene servidor. Actualizá la biblioteca."
    );
    let _lock = runtime::lock_worlds()?;
    ensure!(
        fs::read_to_string(&path).await? == raw,
        "La configuración cambió. Actualizá la biblioteca."
    );
    let kind = if paused {
        ensure!(mode != ProjectMode::Pack, "El servidor ya está desactivado");
        let kind = saved.context("Falta el motor anterior")?;
        if kind == "container" {
            runtime::require(RuntimeKind::Container)?;
        }
        kind
    } else {
        let status = runtime::for_server(id).await?.status(id).await;
        ensure!(
            matches!(status, ServerStatus::Stopped | ServerStatus::Missing),
            "Detené el servidor y comprobá su estado antes de convertirlo"
        );
        current
    };
    if mode != ProjectMode::Server {
        let pack = dir.join("packwiz");
        ensure!(!pack.join("pack.toml").is_symlink(), "Manifiesto no válido");
        if !pack.join("pack.toml").is_file() {
            ensure!(
                !pack.try_exists()? || pack.read_dir()?.next().is_none(),
                "Hay archivos sin manifiesto. Revisá la carpeta packwiz antes de convertir."
            );
            let tmp = tempfile::tempdir_in(&dir)?;
            new_pack(
                tmp.path(),
                env.get("SERVER_NAME").unwrap_or(id),
                loader,
                env.get("MC_VERSION").unwrap_or_default(),
                env.get("ENGINE_BUILD").unwrap_or_default(),
            )
            .await?;
            if pack.try_exists()? {
                fs::remove_dir(&pack).await?;
            }
            fs::rename(tmp.path().join("packwiz"), pack).await?;
        }
    }
    save_mode(&dir, &raw, mode, kind)?;
    Ok(match mode {
        ProjectMode::Pack => "Servidor desactivado. Se conservaron el mundo y los ajustes.",
        ProjectMode::Server => "Solo servidor. El modpack y sus publicaciones se conservan.",
        ProjectMode::Both if paused => "Servidor reactivado. Revisá los mods antes de iniciarlo.",
        ProjectMode::Both => "Modpack habilitado. Revisá Mods antes de publicar.",
    }
    .into())
}

fn validate_install(cfg: &ServerConfigParams) -> Result<()> {
    ensure!(
        cfg.port > 0 && cfg.runtime != RuntimeKind::PackOnly,
        "Elegí un puerto y un motor válidos"
    );
    ensure!(
        !cfg.display_name.contains('"') && !cfg.display_name.chars().any(char::is_control),
        "Nombre de proyecto inválido"
    );
    for version in [
        &cfg.mc_version,
        cfg.loader_version
            .as_ref()
            .context("Falta la versión del cargador")?,
    ] {
        ensure!(
            version.starts_with(|c: char| c.is_ascii_digit())
                && version
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-_+".contains(&b)),
            "Versión inválida"
        );
    }
    let ram = |value: &str| -> Result<u64> {
        let unit = match value.as_bytes().last() {
            Some(b'G' | b'g') => 1024,
            Some(b'M' | b'm') => 1,
            _ => anyhow::bail!("Indicá la RAM en M o G"),
        };
        let n = value[..value.len() - 1]
            .parse::<u32>()
            .context("Memoria inválida")?;
        ensure!(n > 0, "La memoria debe ser positiva");
        Ok(u64::from(n) * unit)
    };
    ensure!(
        ram(&cfg.min_ram)? <= ram(&cfg.max_ram)?,
        "La RAM mínima supera la máxima"
    );
    Ok(())
}

// El pack original nunca sale de su carpeta. Solo se incorporan entradas nuevas.
async fn commit_install(
    temp: &Path,
    dir: &Path,
    finish: impl std::future::Future<Output = Result<()>>,
) -> Result<()> {
    let mut names = Vec::new();
    for entry in temp.read_dir()? {
        let entry = entry?;
        let name = entry.file_name();
        if name == "packwiz" || name == "server.env" {
            continue;
        }
        let dest = dir.join(&name);
        ensure!(
            !entry.file_type()?.is_symlink() && !dest.is_symlink() && !dest.try_exists()?,
            "Ya existe {}. Revisá los archivos antes de instalar.",
            name.to_string_lossy()
        );
        names.push(name);
    }
    let mut moved = Vec::new();
    let result: Result<()> = async {
        for name in names {
            fs::rename(temp.join(&name), dir.join(&name)).await?;
            moved.push(name);
        }
        finish.await
    }
    .await;
    if result.is_err() {
        for name in moved {
            fs::rename(dir.join(&name), temp.join(&name))
                .await
                .context("No se pudo revertir la instalación parcial")?;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn instalacion_reversible_sin_sobrescribir() {
        let dir = tempfile::tempdir().unwrap();
        let temp = tempfile::tempdir_in(dir.path()).unwrap();
        let world = dir.path().join("world");
        fs::write(&world, "original").await.unwrap();
        fs::write(temp.path().join("world"), "ajeno").await.unwrap();
        assert!(commit_install(temp.path(), dir.path(), async { Ok(()) })
            .await
            .is_err());
        assert_eq!(fs::read_to_string(&world).await.unwrap(), "original");
        fs::rename(temp.path().join("world"), temp.path().join("start.sh"))
            .await
            .unwrap();
        assert!(commit_install(temp.path(), dir.path(), async {
            anyhow::bail!("fallo al preparar")
        })
        .await
        .is_err());
        assert!(!dir.path().join("start.sh").exists());
        assert!(temp.path().join("start.sh").is_file());
    }

    #[tokio::test]
    async fn guardar_y_recuperar_modos() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("evento");
        fs::create_dir_all(dir.join("packwiz")).await.unwrap();
        fs::write(dir.join("packwiz/pack.toml"), "name='evento'")
            .await
            .unwrap();
        let mut env = "SERVER_TYPE=fabric\nSERVER_PORT=25577\nRUNTIME=process".to_owned();
        for mode in [
            ProjectMode::Pack,
            ProjectMode::Both,
            ProjectMode::Server,
            ProjectMode::Pack,
        ] {
            save_mode(&dir, &env, mode, "process").unwrap();
            env = fs::read_to_string(dir.join("server.env")).await.unwrap();
            let list = crate::docker::discovery::discover(root.path())
                .await
                .unwrap();
            assert_eq!(list.len(), 1);
            assert_eq!(list[0].port, 25577);
            assert_eq!(list[0].has_pack, mode != ProjectMode::Server);
            assert_eq!(list[0].saved_server, mode == ProjectMode::Pack);
            assert_eq!(runtime::is_pack_only(&dir).await, mode == ProjectMode::Pack);
        }
    }

    #[tokio::test]
    #[ignore = "Descarga Fabric y Minecraft en una instancia temporal. Requiere Java 21 y Packwiz"]
    async fn ciclo_real_instancia_fabric() -> Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("prueba");
        fs::create_dir(&dir).await?;
        runtime::init(root.path()).await;
        crate::system::packwiz::init(root.path());
        let mut cfg = ServerConfigParams {
            source_pack: None,
            display_name: "Prueba".into(),
            server_type: "fabric".into(),
            mc_version: "1.21.1".into(),
            loader_version: Some("0.16.14".into()),
            port: 25571,
            min_ram: "1G".into(),
            max_ram: "2G".into(),
            online_mode: true,
            enforce_secure_profile: true,
            runtime: RuntimeKind::PackOnly,
        };
        config::write_server_env(&dir, &cfg).await?;
        config::update_env_key(&dir, "ENGINE_BUILD", "0.16.14").await?;
        new_pack(&dir, "Prueba", "fabric", "1.21.1", "0.16.14").await?;
        let manifest = fs::read(dir.join("packwiz/pack.toml")).await?;
        let (tx, _rx) = mpsc::unbounded_channel();
        cfg.runtime = RuntimeKind::Process;
        convert(root.path(), "prueba", ProjectMode::Both, Some(cfg), &tx).await?;
        assert!(dir.join("server.jar").is_file());
        let fresh = root.path().join("nuevo");
        fs::create_dir(&fresh).await?;
        fs::copy(dir.join("server.env"), fresh.join("server.env")).await?;
        fs::write(fresh.join("privado.env"), "prueba").await?;
        convert(root.path(), "nuevo", ProjectMode::Pack, None, &tx).await?;
        assert!(fresh.join("packwiz/pack.toml").is_file());
        assert!(!fresh.join("packwiz/privado.env").exists());
        fs::create_dir_all(dir.join("world")).await?;
        fs::write(dir.join("world/level.dat"), "mundo").await?;
        for mode in [ProjectMode::Server, ProjectMode::Pack, ProjectMode::Both] {
            convert(root.path(), "prueba", mode, None, &tx).await?;
            if mode == ProjectMode::Pack {
                assert!(matches!(
                    runtime::start("prueba").await,
                    Err(runtime::RuntimeError::PackOnly)
                ));
            }
            assert_eq!(fs::read(dir.join("packwiz/pack.toml")).await?, manifest);
            assert_eq!(
                fs::read_to_string(dir.join("world/level.dat")).await?,
                "mundo"
            );
        }
        assert_eq!(
            runtime::for_server("prueba").await?.status("prueba").await,
            ServerStatus::Stopped
        );
        Ok(())
    }
}
