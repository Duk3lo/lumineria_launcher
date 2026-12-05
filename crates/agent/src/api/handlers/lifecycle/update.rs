use crate::api::handlers::packwiz;
use crate::api::state::{with_busy_guard, AppState};
use crate::api::utils::EnvFile;
use crate::installer::{config, installer};
use crate::runtime;
use crate::system::packwiz as packwiz_tool;
use protocol::ServerEvent;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::fs;
use tokio::sync::mpsc;

/// Resultado de un paso: si falla, lleva el evento que se envía al cliente.
type Step<T> = Result<T, ServerEvent>;

/// Motor instalado: descripción para el resumen y build para `server.env`.
struct EngineInstall {
    detail: String,
    build_id: String,
}

pub(crate) async fn update_server_request(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    loader_version: Option<String>,
    update_mods: bool,
    update_engine: bool,
    force: bool,
) {
    let tx_clone = tx.clone();
    let root_clone = state.root.clone();
    let busy_clone = state.busy.clone();
    let id_for_guard = id.clone();
    let tx_for_guard = tx.clone();

    tokio::spawn(async move {
        with_busy_guard(busy_clone, id_for_guard, &tx_for_guard, async move {
            update_server(
                id,
                loader_version,
                update_mods,
                update_engine,
                force,
                root_clone,
                tx_clone,
            )
            .await;
        })
        .await;
    });
}

/// Datos y utilidades compartidos por los pasos de una actualización.
struct UpdateJob {
    id: String,
    loader_version: Option<String>,
    force: bool,
    dest_dir: PathBuf,
    pack_dir: PathBuf,
    server_type: String,
    mc_version: String,
    min_ram: String,
    max_ram: String,
    current_build: Option<String>,
    tx: mpsc::UnboundedSender<ServerEvent>,
}

impl UpdateJob {
    fn log(&self, line: impl Into<String>) {
        let _ = self.tx.send(ServerEvent::PackwizLog {
            id: self.id.clone(),
            line: line.into(),
        });
    }

    fn error(message: impl Into<String>) -> ServerEvent {
        ServerEvent::Error {
            message: message.into(),
        }
    }

    /// Velocity: usa la última versión publicada si hay una más nueva.
    async fn resolve_velocity_version(&mut self, client: &reqwest::Client) {
        match installer::latest_velocity_version(client).await {
            Ok(latest) => {
                if latest != self.mc_version {
                    self.log(format!(
                        "🔎 Velocity: hay una versión más nueva disponible ({latest}), actualizando desde {}.",
                        self.mc_version
                    ));
                }
                self.mc_version = latest;
            }
            Err(e) => self.log(format!(
                "⚠️ No pude chequear la última versión de Velocity ({e}), sigo con la configurada ({}).",
                self.mc_version
            )),
        }
    }

    async fn stop_if_running(&self, was_running: bool) -> Step<()> {
        if !was_running {
            return Ok(());
        }
        self.log("⏸️ Deteniendo el servidor para actualizar...");
        runtime::stop(&self.id)
            .await
            .map_err(|e| e.to_event("No pude detener el servidor, aborto la actualización: "))
    }

    /// Actualiza los mods/plugins del pack y los sincroniza con el servidor.
    async fn update_mods(&self, client: &reqwest::Client) -> Step<()> {
        let packwiz_bin = packwiz_tool::ensure()
            .await
            .map_err(|e| Self::error(e.to_string()))?;
        packwiz::ensure_packwiz_initialized(
            &self.dest_dir,
            &self.pack_dir,
            &packwiz_bin,
            &self.id,
            &self.tx,
        )
        .await
        .map_err(|e| ServerEvent::PackwizLog {
            id: self.id.clone(),
            line: format!("❌ {}", e),
        })?;

        self.log("> Buscando actualizaciones de mods/plugins...");
        self.packwiz_update_all(&packwiz_bin).await;
        packwiz_tool::refresh(&self.pack_dir)
            .await
            .map_err(|e| Self::error(e.to_string()))?;

        if runtime::is_pack_only(&self.dest_dir).await {
            self.log("✔ Pack actualizado. Publícalo para que llegue a los jugadores.");
            return Ok(());
        }

        self.log("> Sincronizando mods/plugins actualizados al servidor...");
        match installer::sync_server_mods(
            client,
            "packwiz/pack.toml",
            &self.dest_dir,
            &self.id,
            &self.tx,
        )
        .await
        {
            Err(e) => self.log(format!("❌ Error al sincronizar mods/plugins: {e}")),
            Ok(_) => {
                packwiz::remove_client_only_files(
                    &self.dest_dir,
                    &self.pack_dir,
                    &self.id,
                    &self.tx,
                )
                .await
            }
        }
        Ok(())
    }

    async fn packwiz_update_all(&self, packwiz_bin: &std::path::Path) {
        let Ok(o) = tokio::process::Command::new(packwiz_bin)
            .args(["update", "--all", "-y"])
            .current_dir(&self.pack_dir)
            .output()
            .await
        else {
            return;
        };
        let joined: String = String::from_utf8_lossy(&o.stdout)
            .lines()
            .chain(String::from_utf8_lossy(&o.stderr).lines())
            .filter(|l| !l.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if !joined.is_empty() {
            self.log(joined);
        }
    }

    /// ¿El motor instalado ya es la última compilación? (nunca si `force`).
    async fn engine_is_up_to_date(&self, client: &reqwest::Client) -> bool {
        if self.force {
            return false;
        }
        let latest_id = match self.server_type.as_str() {
            "paper" | "velocity" | "folia" => {
                installer::latest_papermc_build(client, &self.server_type, &self.mc_version)
                    .await
                    .ok()
                    .map(|(_, build)| build)
            }
            "fabric" | "neoforge" | "forge" => self.loader_version.clone(),
            _ => None,
        };
        matches!((&latest_id, &self.current_build), (Some(l), Some(c)) if l == c)
    }

    /// Reinstala el motor y recrea el contenedor. Devuelve el detalle para el resumen.
    async fn update_engine(&self, client: &reqwest::Client) -> Step<String> {
        if self.engine_is_up_to_date(client).await {
            self.log(format!(
                "✅ El motor ya está en la última compilación ({}). No hace falta reinstalar.",
                self.current_build.clone().unwrap_or_default()
            ));
            return Ok(format!("{} (ya estaba al día)", self.mc_version));
        }

        self.log("🧹 Limpiando binarios del motor anterior...");
        if let Err(e) = clean_engine_files(&self.dest_dir).await {
            self.log(format!(
                "⚠️ No pude limpiar del todo los archivos viejos: {e}"
            ));
        }

        let installed = self.install_engine(client).await?;
        self.log(format!("✔ Motor instalado: {}", installed.detail));
        self.save_engine_settings(&installed.build_id).await;

        runtime::prepare(
            &self.id,
            &self.dest_dir,
            &self.server_type,
            &self.mc_version,
        )
        .await
        .map_err(|e| e.to_event("No pude recrear el entorno de ejecución: "))?;
        Ok(installed.detail)
    }

    fn required_loader(&self, label: &str) -> Step<String> {
        self.loader_version
            .clone()
            .ok_or_else(|| Self::error(format!("Falta 'loader_version' para actualizar {label}.")))
    }

    async fn install_engine(&self, client: &reqwest::Client) -> Step<EngineInstall> {
        let java_major = runtime::java_major(&self.server_type, &self.mc_version);
        let mc = &self.mc_version;
        let (dest, id, tx) = (&self.dest_dir, &self.id, &self.tx);
        let (min_ram, max_ram) = (&self.min_ram, &self.max_ram);

        let result = match self.server_type.as_str() {
            "paper" | "velocity" | "folia" => installer::install_papermc(
                client,
                &self.server_type,
                mc,
                dest,
                id,
                tx,
                min_ram,
                max_ram,
            )
            .await
            .map(|(jar_name, build_number)| EngineInstall {
                detail: format!("{} ({})", mc, jar_name),
                build_id: build_number,
            }),
            "fabric" => {
                let loader = self.required_loader("Fabric")?;
                installer::install_fabric(
                    client, mc, &loader, dest, id, tx, min_ram, max_ram, java_major,
                )
                .await
                .map(|_| EngineInstall {
                    detail: format!("Fabric {} (MC {})", loader, mc),
                    build_id: loader,
                })
            }
            "neoforge" => {
                let loader = self.required_loader("NeoForge")?;
                let url = format!("https://maven.neoforged.net/releases/net/neoforged/neoforge/{0}/neoforge-{0}-installer.jar", loader);
                installer::install_mod_installer(
                    &url,
                    &format!("neoforge-{}-installer.jar", loader),
                    dest,
                    id,
                    tx,
                    min_ram,
                    max_ram,
                    java_major,
                )
                .await
                .map(|_| EngineInstall {
                    detail: format!("NeoForge {} (MC {})", loader, mc),
                    build_id: loader,
                })
            }
            "forge" => {
                let loader = self.required_loader("Forge")?;
                let url = format!("https://maven.minecraftforge.net/net/minecraftforge/forge/{0}/forge-{0}-installer.jar", loader);
                installer::install_mod_installer(
                    &url,
                    &format!("forge-{}-installer.jar", loader),
                    dest,
                    id,
                    tx,
                    min_ram,
                    max_ram,
                    java_major,
                )
                .await
                .map(|_| EngineInstall {
                    detail: format!("Forge {} (MC {})", loader, mc),
                    build_id: loader,
                })
            }
            other => {
                return Err(Self::error(format!(
                    "Motor '{other}' no soporta actualización automática."
                )))
            }
        };
        result.map_err(|e| runtime::error_event(&e, "Error al reinstalar el motor: "))
    }

    /// Guarda en `server.env` el build instalado (y la versión, en Velocity).
    async fn save_engine_settings(&self, build_id: &str) {
        if let Err(e) = config::update_env_key(&self.dest_dir, "ENGINE_BUILD", build_id).await {
            self.log(format!("⚠️ No pude guardar el build instalado: {e}"));
        }
        if self.server_type == "velocity" {
            if let Err(e) =
                config::update_env_key(&self.dest_dir, "MC_VERSION", &self.mc_version).await
            {
                self.log(format!(
                    "⚠️ No pude guardar la nueva versión de Velocity: {e}"
                ));
            }
        }
    }
}

fn update_summary(update_mods: bool, update_engine: bool, engine_detail: Option<&str>) -> String {
    let detail = engine_detail.map(|d| format!(": {d}")).unwrap_or_default();
    match (update_mods, update_engine) {
        (true, true) => format!("Servidor actualizado (mods/plugins + motor{detail})"),
        (true, false) => "Mods/plugins actualizados y sincronizados".to_string(),
        (false, true) => format!("Motor actualizado{detail}"),
        (false, false) => unreachable!(),
    }
}

async fn update_server(
    id: String,
    loader_version: Option<String>,
    update_mods: bool,
    update_engine: bool,
    force: bool,
    root: Arc<PathBuf>,
    tx: mpsc::UnboundedSender<ServerEvent>,
) {
    if !update_mods && !update_engine {
        let _ = tx.send(UpdateJob::error("No se seleccionó nada para actualizar."));
        return;
    }

    let dest_dir = root.join(&id);
    let Ok(env_data) = fs::read_to_string(dest_dir.join("server.env")).await else {
        let _ = tx.send(UpdateJob::error(
            "No encontré la configuración del servidor.",
        ));
        return;
    };
    let env = EnvFile::parse(&env_data);
    let mut job = UpdateJob {
        loader_version,
        force,
        pack_dir: dest_dir.join("packwiz"),
        server_type: env.get("SERVER_TYPE").unwrap_or("paper").to_string(),
        mc_version: env.get("MC_VERSION").unwrap_or("latest").to_string(),
        min_ram: env.get("MIN_RAM").unwrap_or("1G").to_string(),
        max_ram: env.get("MAX_RAM").unwrap_or("4G").to_string(),
        current_build: env.get("ENGINE_BUILD").map(str::to_string),
        dest_dir,
        id,
        tx,
    };
    let client = crate::api::utils::http_client();

    if update_engine && runtime::is_pack_only(&job.dest_dir).await {
        let _ = job.tx.send(UpdateJob::error(
            "Un pack sin servidor no tiene motor que actualizar.",
        ));
        return;
    }

    if job.server_type == "velocity" && update_engine {
        job.resolve_velocity_version(client).await;
    }

    // Antes de detener nada: instalar packwiz puede tardar o fallar.
    if update_mods {
        if let Err(e) = packwiz_tool::ensure().await {
            let _ = job.tx.send(UpdateJob::error(e.to_string()));
            return;
        }
    }

    let was_running = runtime::is_running(&job.id).await;
    if let Err(event) = job.stop_if_running(was_running).await {
        let _ = job.tx.send(event);
        return;
    }

    let mut engine_detail = None;
    let result = async {
        if update_mods {
            job.update_mods(client).await?;
        }
        if update_engine {
            engine_detail = Some(job.update_engine(client).await?);
        }
        Ok::<(), ServerEvent>(())
    }
    .await;

    if let Err(event) = result {
        let _ = job.tx.send(event);
        if was_running {
            let _ = runtime::start(&job.id).await;
        }
        return;
    }

    if was_running {
        job.log("▶️ Reiniciando el servidor...");
        if let Err(e) = runtime::start(&job.id).await {
            let _ = job.tx.send(e.to_event("No pude reiniciar el servidor: "));
            return;
        }
    }

    let _ = job.tx.send(ServerEvent::Ack {
        ok: true,
        message: Some(update_summary(
            update_mods,
            update_engine,
            engine_detail.as_deref(),
        )),
    });
}

async fn clean_engine_files(dest_dir: &std::path::Path) -> std::io::Result<()> {
    let mut entries = tokio::fs::read_dir(dest_dir).await?;
    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("jar") {
            let _ = tokio::fs::remove_file(&path).await;
        }
    }
    let libraries = dest_dir.join("libraries");
    if libraries.is_dir() {
        let _ = tokio::fs::remove_dir_all(&libraries).await;
    }
    Ok(())
}
