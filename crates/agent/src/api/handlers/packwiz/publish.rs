use super::init::ensure_packwiz_initialized;
use super::sync::sync_mods_to_running_server;
use crate::api::state::{with_busy_guard, AppState};
use crate::api::utils::EnvFile;
use crate::own_mods;
use crate::publication;
use crate::published;
use crate::publisher::PublishTarget;
use crate::system::packwiz;
use lumineria_common::bridge::{self, Bridge, Mode};
use protocol::{PackServerUpdate, PackwizImage, ServerEvent};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::fs;
use tokio::sync::{mpsc, Mutex, RwLock};

fn display_loader_name(server_type: &str) -> String {
    match server_type.to_lowercase().as_str() {
        "neoforge" => "NeoForge".to_string(),
        "forge" => "Forge".to_string(),
        "fabric" => "Fabric".to_string(),
        "paper" => "Paper".to_string(),
        "velocity" => "Velocity".to_string(),
        "folia" => "Folia".to_string(),
        other => {
            let mut c = other.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => other.to_string(),
            }
        }
    }
}

fn loader_installer_url(server_type: &str, build: &str) -> String {
    match server_type.to_lowercase().as_str() {
        "neoforge" => format!(
            "https://maven.neoforged.net/releases/net/neoforged/neoforge/{0}/neoforge-{0}-installer.jar",
            build
        ),
        "forge" => format!(
            "https://maven.minecraftforge.net/net/minecraftforge/forge/{0}/forge-{0}-installer.jar",
            build
        ),
        _ => String::new(),
    }
}

fn version_id_for(server_type: &str, mc_version: &str, build: &Option<String>) -> String {
    match server_type.to_lowercase().as_str() {
        "forge" => match build {
            Some(b) if !b.is_empty() => {
                let build_only = b
                    .strip_prefix(&format!("{}-", mc_version))
                    .unwrap_or(b.as_str());
                format!("{}-forge-{}", mc_version, build_only)
            }
            _ => format!("{}-forge-desconocida", mc_version),
        },
        other => match build {
            Some(b) if !b.is_empty() => format!("{}-{}", other, b),
            _ => format!("{}-desconocida", other),
        },
    }
}

/// Datos del servidor que van a `modpacks.json`.
struct PackMeta {
    title: String,
    mc_version: String,
    server_type: String,
    engine_build: Option<String>,
}

impl PackMeta {
    fn from_env(env: &EnvFile) -> Self {
        Self {
            title: env
                .get("SERVER_NAME")
                .unwrap_or("Servidor Lumineria")
                .to_string(),
            mc_version: env.get("MC_VERSION").unwrap_or("1.21.1").to_string(),
            server_type: env.get("SERVER_TYPE").unwrap_or("neoforge").to_string(),
            engine_build: env.get("ENGINE_BUILD").map(str::to_string),
        }
    }
}

type Busy = Arc<Mutex<HashSet<String>>>;

/// Estado compartido por los pasos de una publicación. Cada paso devuelve
/// `Err(línea)` con el mensaje (ya formateado) que se muestra en el log.
struct PublishJob {
    bridge: Option<Mode>,
    root: Arc<PathBuf>,
    busy: Busy,
    id: String,
    pack_key: String,
    dest_dir: PathBuf,
    pack_dir: PathBuf,
    database_dir: PathBuf,
    domain: String,
    featured: Option<bool>,
    server: PackServerUpdate,
    tx: mpsc::UnboundedSender<ServerEvent>,
}

impl PublishJob {
    fn log(&self, line: impl Into<String>) {
        let _ = self.tx.send(ServerEvent::PackwizLog {
            id: self.id.clone(),
            line: line.into(),
        });
    }

    async fn run(
        &self,
        image: Option<PackwizImage>,
        target: &Arc<RwLock<PublishTarget>>,
    ) -> Result<(), String> {
        self.log(format!("> Iniciando publicación de '{}'...", self.pack_key));
        if is_local_only(&self.domain) {
            self.log(format!(
                "⚠️ La URL pública es '{}': solo funciona en esta máquina y los jugadores no podrán descargar el pack. Configúrala en Publicación.",
                self.domain
            ));
        }

        let _turn = published::lock().await;
        let target = target.read().await.clone();
        let parent = self.pull(&target).await?;

        let meta = self.read_meta().await;
        if !crate::installer::packwiz_db::is_client_loader(&meta.server_type) {
            return Err(format!(
                "❌ '{}' es un loader de servidor: solo se publican packs Forge, NeoForge o Fabric.",
                meta.server_type
            ));
        }

        let bridge = self
            .prepare_bridge(&meta)
            .await
            .map_err(|e| format!("Puente de eventos: {e}"))?;
        self.init_pack().await?;
        self.refresh_own_jars().await?;
        self.refresh_pack().await?;
        let record = publication::Record::new(&self.pack_key, &self.pack_dir);
        let snapshot = published::snapshot(&self.pack_dir)
            .await
            .map_err(|e| format!("❌ No pude leer el pack: {e:#}"))?;
        if matches!(target, PublishTarget::Github { .. }) {
            crate::github::validate_pack(&self.pack_dir).map_err(|e| format!("❌ {e:#}"))?;
        }
        let image_filename = self.save_cover_image(image).await;
        self.register_in_database(meta, bridge, &image_filename)
            .await?;
        self.log("✅ modpacks.json actualizado localmente.");

        let head = match self.upload(&target, parent.as_deref()).await {
            Ok(head) => head,
            Err(e) => {
                published::failed(&self.root, &target);
                return Err(e);
            }
        };
        let done = published::Done::Pack {
            server_dir: &self.dest_dir,
            key: &self.pack_key,
            snapshot,
        };
        if let Err(e) = record
            .save(&self.dest_dir)
            .map_err(anyhow::Error::from)
            .and_then(|()| published::published(&self.root, &target, head, done))
        {
            self.log(format!("⚠️ No pude anotar la publicación: {e:#}"));
        }
        self.sync_server().await;
        let _ = self.tx.send(ServerEvent::Ack {
            ok: true,
            message: Some("Publicación completada".into()),
        });
        Ok(())
    }

    /// Trae lo publicado antes de publicar encima. Devuelve la revisión de partida.
    async fn pull(&self, target: &PublishTarget) -> Result<Option<String>, String> {
        let options = published::Options {
            own: Some(&self.id),
            restore: false,
        };
        let report = published::sync(&self.root, &self.busy, target, options)
            .await
            .map_err(|e| format!("❌ No pude comprobar lo publicado: {e:#}"))?;
        for line in report.changes.iter().chain(&report.warnings) {
            self.log(format!("🔄 {line}"));
        }
        if report.conflicts.contains(&self.id) {
            return Err(format!(
                "❌ No se publicó '{}': otra persona cambió los mismos archivos. Quedó su versión y la tuya está en la papelera. Revisá el pack y volvé a publicar.",
                self.id
            ));
        }
        if matches!(target, PublishTarget::Github { .. }) {
            if let Some(owner) = published::other_owner(&self.root, &self.dest_dir, &self.pack_key)
            {
                return Err(format!(
                    "❌ '{}' ya está publicado desde el proyecto '{owner}'. Elegí otra clave.",
                    self.pack_key
                ));
            }
        }
        Ok(report.head)
    }

    async fn init_pack(&self) -> Result<(), String> {
        let packwiz_bin = packwiz::ensure()
            .await
            .map_err(|e| format!("❌ Publicación abortada: {e}"))?;
        ensure_packwiz_initialized(
            &self.dest_dir,
            &self.pack_dir,
            &packwiz_bin,
            &self.id,
            &self.tx,
        )
        .await
        .map_err(|e| format!("❌ {}", e))
    }

    /// Apunta los mods propios a la URL definitiva del pack.
    async fn refresh_own_jars(&self) -> Result<(), String> {
        let pack_url = format!("{}/{}", self.domain, self.pack_key);
        match own_mods::refresh_own_jars(&self.pack_dir, &pack_url).await {
            Ok(0) => Ok(()),
            Ok(n) => {
                self.log(format!(
                    "🔗 {n} mod(s) propio(s) apuntan a {pack_url}/{}/",
                    own_mods::OWN_JARS_DIR
                ));
                Ok(())
            }
            Err(e) => Err(format!("❌ No pude actualizar los mods propios: {e:#}")),
        }
    }

    async fn refresh_pack(&self) -> Result<(), String> {
        self.log("> Regenerando base de datos global ('packwiz refresh')...");
        let log = packwiz::refresh(&self.pack_dir)
            .await
            .map_err(|e| format!("❌ Publicación abortada: {e}"))?;
        if !log.is_empty() {
            self.log(log);
        }
        Ok(())
    }

    async fn read_meta(&self) -> PackMeta {
        let env_data = fs::read_to_string(self.dest_dir.join("server.env"))
            .await
            .unwrap_or_default();
        PackMeta::from_env(&EnvFile::parse(&env_data))
    }

    /// Guarda la portada enviada (o reutiliza la anterior / la de por defecto)
    /// y devuelve el nombre del archivo.
    async fn save_cover_image(&self, image: Option<PackwizImage>) -> String {
        let images_dir = self.database_dir.join("images");
        let _ = tokio::fs::create_dir_all(&images_dir).await;
        let fallback = || async {
            existing_image_filename(&images_dir, &self.pack_key)
                .await
                .unwrap_or_else(|| {
                    // Sin portada propia ni `smp.png`, la entrada va sin imagen.
                    if images_dir.join("smp.png").is_file() {
                        "smp.png".to_string()
                    } else {
                        String::new()
                    }
                })
        };
        let Some(img) = image else {
            return fallback().await;
        };

        use base64::{engine::general_purpose::STANDARD, Engine as _};
        let Ok(bytes) = STANDARD.decode(&img.data_base64) else {
            self.log(
                "⚠️ Error decodificando la imagen enviada, uso la anterior o la de por defecto.",
            );
            return fallback().await;
        };
        let ext = std::path::Path::new(&img.filename)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("png");
        let saved_name = format!("{}.{}", self.pack_key, ext);
        match tokio::fs::write(images_dir.join(&saved_name), bytes).await {
            Ok(_) => {
                self.log(format!(
                    "🖼️ Imagen de portada guardada como '{}'.",
                    saved_name
                ));
                saved_name
            }
            Err(e) => {
                self.log(format!(
                    "⚠️ No pude guardar la imagen ({e}), uso la anterior o la de por defecto."
                ));
                fallback().await
            }
        }
    }

    async fn prepare_bridge(&self, meta: &PackMeta) -> anyhow::Result<Bridge> {
        let mode = match self.bridge {
            Some(m) => m,
            None => crate::installer::packwiz_db::read_entry(&self.database_dir, &self.pack_key)
                .await?
                .map(|e| e.bridge.mode)
                .unwrap_or_default(),
        };
        if mode == Mode::Disabled {
            return Ok(Bridge::default());
        }
        let name = bridge::filename(&meta.mc_version, &meta.server_type)?;
        let path = self.database_dir.with_file_name("puentes").join(&name);
        let info = fs::symlink_metadata(&path)
            .await
            .map_err(|e| anyhow::anyhow!("Falta puentes/{name} o no se puede leer ({e})"))?;
        anyhow::ensure!(
            info.is_file() && info.len() <= bridge::LIMIT as u64,
            "Archivo de puente inválido"
        );
        let bytes = fs::read(path).await?;
        let sha256 = bridge::validate(&bytes, &meta.mc_version, &meta.server_type)?;
        let dir = self.database_dir.join("images");
        fs::create_dir_all(&dir).await?;
        let temp = tempfile::NamedTempFile::new_in(&dir)?;
        fs::write(temp.path(), bytes).await?;
        temp.persist(dir.join(format!("puente-{sha256}.jar")))?;
        Ok(Bridge { mode, sha256 })
    }
    async fn register_in_database(
        &self,
        meta: PackMeta,
        bridge: Bridge,
        image_filename: &str,
    ) -> Result<(), String> {
        let build_str = meta.engine_build.clone().unwrap_or_default();
        let previous = crate::installer::packwiz_db::read_entry(&self.database_dir, &self.pack_key)
            .await
            .map_err(|e| e.to_string())?;
        let (featured, server) = crate::installer::packwiz_db::resolve_publish_fields(
            previous.as_ref(),
            self.featured,
            &self.server,
        );
        let entry = crate::installer::packwiz_db::ModpackEntry {
            bridge,
            title: meta.title,
            version_id: version_id_for(&meta.server_type, &meta.mc_version, &meta.engine_build),
            java_version: u32::from(lumineria_common::java::java_major_for(&meta.mc_version)),
            loader_name: display_loader_name(&meta.server_type),
            loader_url: loader_installer_url(&meta.server_type, &build_str),
            packwiz_url: format!("{}/{}/pack.toml", self.domain, self.pack_key),
            image: if image_filename.is_empty() {
                String::new()
            } else {
                format!("{}/images/{}", self.domain, image_filename)
            },
            mc_version: meta.mc_version,
            featured,
            server,
            studio: publication::read_brand(&self.dest_dir),
        };
        crate::installer::packwiz_db::upsert_entry(&self.database_dir, &self.pack_key, entry)
            .await
            .map_err(|e| format!("❌ Fallo al generar modpacks.json: {}", e))
    }

    async fn upload(
        &self,
        target: &PublishTarget,
        parent: Option<&str>,
    ) -> Result<Option<String>, String> {
        let head = crate::publisher::publish_packwiz(
            target,
            &self.pack_dir,
            &self.database_dir,
            &self.pack_key,
            parent,
        )
        .await
        .map_err(|e| format!("❌ Error en publicación: {e:#}"))?;
        self.log("🚀 Sincronización completada. El modpack está en línea.");
        Ok(head)
    }

    /// Deja el servidor local con los mods recién publicados.
    async fn sync_server(&self) {
        if crate::runtime::is_pack_only(&self.dest_dir).await {
            return;
        }
        match sync_mods_to_running_server(&self.dest_dir, &self.id, &self.tx).await {
            Ok(()) => self.log("✅ Mods del servidor actualizados (archivos viejos eliminados)."),
            Err(e) => self.log(format!("❌ Error al sincronizar mods del servidor: {e}")),
        }
    }
}

/// ¿La URL solo se puede abrir desde esta máquina o red local?
fn is_local_only(domain: &str) -> bool {
    let host = domain
        .split("://")
        .nth(1)
        .unwrap_or(domain)
        .split('/')
        .next()
        .unwrap_or_default();
    let host = host.split(':').next().unwrap_or(host);
    host == "localhost"
        || host.parse::<std::net::IpAddr>().is_ok_and(|ip| match ip {
            std::net::IpAddr::V4(v4) => v4.is_loopback() || v4.is_private(),
            std::net::IpAddr::V6(v6) => v6.is_loopback(),
        })
}

/// URL pública que verán los jugadores. Con destino GitHub, si la guardada no es una URL
/// `https` (p. ej. el `http://localhost` por defecto), se usa la de GitHub Pages: si no,
/// el catálogo publicaría enlaces que solo funcionan en esta máquina.
pub(crate) fn public_domain(configured: String, target: &PublishTarget) -> String {
    match target {
        PublishTarget::Github { repo, .. } if !configured.starts_with("https://") => {
            crate::github::pages_url(repo)
        }
        _ => configured,
    }
}

pub(crate) async fn publish(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    pack_key: String,
    image: Option<PackwizImage>,
    featured: Option<bool>,
    (server, bridge): (PackServerUpdate, Option<Mode>),
) {
    let target = state.publish_target.clone();
    let busy = state.busy.clone();
    let tx_for_guard = tx.clone();
    let dest_dir = state.root.join(&id);
    let job = PublishJob {
        root: state.root.clone(),
        busy: busy.clone(),
        bridge,
        id: id.clone(),
        pack_key: crate::docker::discovery::sanitize_container_name(&pack_key),
        pack_dir: dest_dir.join("packwiz"),
        database_dir: state.root.join("lumineria_database"),
        dest_dir,
        domain: public_domain(state.domain.read().await.clone(), &*target.read().await),
        featured,
        server,
        tx: tx.clone(),
    };

    tokio::spawn(async move {
        with_busy_guard(busy, id, &tx_for_guard, async move {
            if let Err(line) = job.run(image, &target).await {
                job.log(line.clone());
                // También como error: desde la biblioteca no se ve el registro del pack.
                let _ = job.tx.send(ServerEvent::Error { message: line });
            }
        })
        .await;
    });
}

pub(crate) async fn unpublish(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    pack_key: String,
) {
    let tx_clone = tx.clone();
    let root_clone = state.root.clone();
    let target_arc = state.publish_target.clone();
    let busy = state.busy.clone();
    tokio::spawn(async move {
        let pack_key = crate::docker::discovery::sanitize_container_name(&pack_key);
        let database_dir = root_clone.join("lumineria_database");
        let _ = tx_clone.send(ServerEvent::PackwizLog {
            id: id.clone(),
            line: format!("> Quitando publicación de '{}'...", pack_key),
        });

        let _turn = published::lock().await;
        let target_value = target_arc.read().await.clone();
        let options = published::Options {
            own: Some(&id),
            restore: false,
        };
        let parent = match published::sync(&root_clone, &busy, &target_value, options).await {
            Ok(report) => report.head,
            Err(e) => {
                let line = format!("❌ No pude comprobar lo publicado: {e:#}");
                let _ = tx_clone.send(ServerEvent::PackwizLog {
                    id,
                    line: line.clone(),
                });
                let _ = tx_clone.send(ServerEvent::Error { message: line });
                return;
            }
        };

        let existed =
            match crate::installer::packwiz_db::remove_entry(&database_dir, &pack_key).await {
                Ok(existed) => existed,
                Err(e) => {
                    let _ = tx_clone.send(ServerEvent::PackwizLog {
                        id: id.clone(),
                        line: format!("❌ {}", e),
                    });
                    return;
                }
            };

        if !existed {
            let _ = tx_clone.send(ServerEvent::PackwizLog {
                id: id.clone(),
                line: "ℹ️ Ese pack no estaba registrado en modpacks.json.".into(),
            });
        }

        let result = crate::publisher::unpublish_packwiz(
            &target_value,
            &database_dir,
            &pack_key,
            parent.as_deref(),
        )
        .await;
        match result {
            Ok(head) => {
                publication::forget(&root_clone.join(&id), &pack_key);
                let done = published::Done::Removed(&pack_key);
                if let Err(e) = published::published(&root_clone, &target_value, head, done) {
                    tracing::warn!("no pude anotar la retirada: {e:#}");
                }
                let _ = tx_clone.send(ServerEvent::PackwizLog {
                    id: id.clone(),
                    line: "🗑️ Publicación eliminada.".into(),
                });
            }
            Err(e) => {
                published::failed(&root_clone, &target_value);
                let _ = tx_clone.send(ServerEvent::PackwizLog {
                    id: id.clone(),
                    line: format!("❌ Error al despublicar: {e:#}"),
                });
            }
        }
    });
}

async fn existing_image_filename(images_dir: &std::path::Path, pack_key: &str) -> Option<String> {
    let mut entries = tokio::fs::read_dir(images_dir).await.ok()?;
    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        if path.file_stem().and_then(|s| s.to_str()) == Some(pack_key) {
            return path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.to_string());
        }
    }
    None
}

#[cfg(test)]
mod public_domain_tests {
    use super::*;
    use crate::github::Secret;

    fn github() -> PublishTarget {
        PublishTarget::Github {
            repo: "Duk3lo/lumineria-packs".into(),
            token: Secret("t".into()),
            base_path: "/b".into(),
            web_root: "/w".into(),
        }
    }

    #[test]
    fn con_github_el_localhost_se_cambia_por_la_url_de_pages() {
        assert_eq!(
            public_domain("http://localhost".into(), &github()),
            "https://duk3lo.github.io/lumineria-packs"
        );
    }

    #[test]
    fn detecta_urls_que_solo_funcionan_en_local() {
        assert!(is_local_only("http://localhost"));
        assert!(is_local_only("http://localhost:8080/x"));
        assert!(is_local_only("http://192.168.1.5"));
        assert!(!is_local_only("https://duk3lo.github.io/lumineria-packs"));
        assert!(!is_local_only("http://158.247.125.204"));
    }

    #[test]
    fn una_url_https_propia_se_respeta() {
        assert_eq!(
            public_domain("https://packs.example.org".into(), &github()),
            "https://packs.example.org"
        );
    }
}
