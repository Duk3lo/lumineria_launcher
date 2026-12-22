//! Cómo se ejecuta un servidor de Minecraft: contenedor (podman/docker) o
//! proceso Java directo. El resto del agente solo habla con [`ServerRuntime`].

mod container;
mod process;

use protocol::{RuntimeKind, ServerEvent, ServerStatus};
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::OnceLock;
use tokio::sync::{mpsc, RwLock, RwLockReadGuard, RwLockWriteGuard};

pub(crate) use container::{ContainerEngine, ContainerRuntime};
pub(crate) use process::ProcessRuntime;

const UNAVAILABLE: &str =
    "No se detectó podman ni docker en este equipo: usa el modo Java directo o instala podman.";

#[derive(Debug, thiserror::Error)]
pub enum RuntimeError {
    /// No hay ningún runtime capaz de atender la petición.
    #[error("{UNAVAILABLE}")]
    Unavailable,
    #[error("Este pack no tiene servidor en el manager: solo se publica para los jugadores.")]
    PackOnly,
    #[error("{program} {action} falló para '{id}'{}", fmt_detail(.detail))]
    CommandFailed {
        program: &'static str,
        action: String,
        id: String,
        detail: String,
    },
    #[error("no pude ejecutar {program}: {source}")]
    Spawn {
        program: &'static str,
        source: std::io::Error,
    },
    #[error("{0}")]
    Other(String),
}

fn fmt_detail(detail: &str) -> String {
    if detail.is_empty() {
        String::new()
    } else {
        format!(": {detail}")
    }
}

impl RuntimeError {
    /// Evento para el cliente: `Unavailable` tiene el suyo para que el manager
    /// pueda mostrar el aviso persistente.
    pub fn to_event(&self, context: &str) -> ServerEvent {
        match self {
            Self::Unavailable => ServerEvent::RuntimeUnavailable {
                message: self.to_string(),
            },
            other => ServerEvent::Error {
                message: format!("{context}{other}"),
            },
        }
    }
}

/// Como [`RuntimeError::to_event`] para errores ya convertidos a `anyhow`.
pub fn error_event(error: &anyhow::Error, context: &str) -> ServerEvent {
    match error.downcast_ref::<RuntimeError>() {
        Some(e) => e.to_event(context),
        None => ServerEvent::Error {
            message: format!("{context}{error}"),
        },
    }
}

/// Lo necesario para crear el entorno de ejecución de un servidor.
pub struct ServerSpec<'a> {
    pub id: &'a str,
    pub dir: &'a Path,
    pub java_major: u32,
}

/// `java <args>` ejecutado en el directorio del servidor (instaladores, etc.).
pub struct JavaJob<'a> {
    pub dir: &'a Path,
    pub java_major: u32,
    pub args: &'a [String],
}

/// Versión de Java que necesita un servidor (Velocity siempre la más nueva).
pub fn java_major(server_type: &str, mc_version: &str) -> u32 {
    if server_type == "velocity" {
        return 25;
    }
    u32::from(lumineria_common::java::java_major_for(mc_version))
}

pub(crate) trait ServerRuntime {
    /// Deja listo el entorno de ejecución (p. ej. crea el contenedor).
    async fn prepare(&self, spec: &ServerSpec<'_>) -> Result<(), RuntimeError>;
    async fn start(&self, id: &str) -> Result<(), RuntimeError>;
    async fn stop(&self, id: &str) -> Result<(), RuntimeError>;
    /// Parada forzosa sin cierre ordenado.
    async fn kill(&self, id: &str) -> Result<(), RuntimeError>;
    async fn restart(&self, id: &str) -> Result<(), RuntimeError>;
    async fn status(&self, id: &str) -> ServerStatus;
    /// Envía las últimas `tail` líneas y sigue la salida mientras el servidor corra.
    async fn stream_logs(
        &self,
        id: &str,
        tail: u32,
        tx: mpsc::UnboundedSender<String>,
    ) -> Result<(), RuntimeError>;
    /// Escribe un comando en la consola del servidor.
    async fn send_command(&self, id: &str, command: &str) -> Result<(), RuntimeError>;
    /// Detiene el servidor y quita su entorno; los datos no se tocan.
    async fn remove(&self, id: &str) -> Result<(), RuntimeError>;
    async fn run_java(&self, job: &JavaJob<'_>) -> Result<Output, RuntimeError>;
}

#[derive(Debug, Clone)]
pub(crate) enum Runtime {
    Container(ContainerRuntime),
    Process(ProcessRuntime),
}

impl ServerRuntime for Runtime {
    async fn prepare(&self, spec: &ServerSpec<'_>) -> Result<(), RuntimeError> {
        match self {
            Self::Container(r) => r.prepare(spec).await,
            Self::Process(r) => r.prepare(spec).await,
        }
    }
    async fn start(&self, id: &str) -> Result<(), RuntimeError> {
        match self {
            Self::Container(r) => r.start(id).await,
            Self::Process(r) => r.start(id).await,
        }
    }
    async fn stop(&self, id: &str) -> Result<(), RuntimeError> {
        match self {
            Self::Container(r) => r.stop(id).await,
            Self::Process(r) => r.stop(id).await,
        }
    }
    async fn kill(&self, id: &str) -> Result<(), RuntimeError> {
        match self {
            Self::Container(r) => r.kill(id).await,
            Self::Process(r) => r.kill(id).await,
        }
    }
    async fn restart(&self, id: &str) -> Result<(), RuntimeError> {
        match self {
            Self::Container(r) => r.restart(id).await,
            Self::Process(r) => r.restart(id).await,
        }
    }
    async fn status(&self, id: &str) -> ServerStatus {
        match self {
            Self::Container(r) => r.status(id).await,
            Self::Process(r) => r.status(id).await,
        }
    }
    async fn stream_logs(
        &self,
        id: &str,
        tail: u32,
        tx: mpsc::UnboundedSender<String>,
    ) -> Result<(), RuntimeError> {
        match self {
            Self::Container(r) => r.stream_logs(id, tail, tx).await,
            Self::Process(r) => r.stream_logs(id, tail, tx).await,
        }
    }
    async fn send_command(&self, id: &str, command: &str) -> Result<(), RuntimeError> {
        match self {
            Self::Container(r) => r.send_command(id, command).await,
            Self::Process(r) => r.send_command(id, command).await,
        }
    }
    async fn remove(&self, id: &str) -> Result<(), RuntimeError> {
        match self {
            Self::Container(r) => r.remove(id).await,
            Self::Process(r) => r.remove(id).await,
        }
    }
    async fn run_java(&self, job: &JavaJob<'_>) -> Result<Output, RuntimeError> {
        match self {
            Self::Container(r) => r.run_java(job).await,
            Self::Process(r) => r.run_java(job).await,
        }
    }
}

/// Runtimes detectados al arrancar el agente.
#[derive(Debug)]
pub struct Runtimes {
    root: PathBuf,
    container: Option<ContainerRuntime>,
    process: ProcessRuntime,
}

// Se detecta una vez al arrancar y el resto del agente (incluidos helpers sin
// acceso al estado de la conexión) consulta el mismo resultado.
static RUNTIMES: OnceLock<Runtimes> = OnceLock::new();

/// Detecta los runtimes disponibles y los deja accesibles para todo el agente.
pub async fn init(root: &Path) {
    let container = ContainerEngine::detect().await.map(ContainerRuntime::new);
    match &container {
        Some(c) => tracing::info!("Runtime de contenedores: {}", c.engine().program()),
        None => tracing::warn!("{UNAVAILABLE}"),
    }
    let process = ProcessRuntime::new(root);
    process.reap_orphans().await;
    let _ = RUNTIMES.set(Runtimes {
        root: root.to_path_buf(),
        container,
        process,
    });
}

/// Detiene los servidores en modo Java directo (cierre ordenado del agente).
pub async fn shutdown() {
    if let Some(runtimes) = RUNTIMES.get() {
        runtimes.process.stop_all().await;
    }
}

/// Nombres de los runtimes disponibles para el `Welcome`: el motor de
/// contenedores detectado (`podman`/`docker`) y `process` (Java directo).
pub fn available() -> Vec<String> {
    let Some(runtimes) = RUNTIMES.get() else {
        return Vec::new();
    };
    let mut names: Vec<String> = runtimes
        .container
        .iter()
        .map(|c| c.engine().program().to_string())
        .collect();
    names.push("process".to_string());
    names
}

/// Runtime del servidor `id`, según la clave `RUNTIME` de su `server.env`
/// (los servidores anteriores no la tienen: son de contenedor).
pub(crate) async fn for_server(id: &str) -> Result<Runtime, RuntimeError> {
    let runtimes = RUNTIMES.get().ok_or(RuntimeError::Unavailable)?;
    for_dir(&runtimes.root.join(id)).await
}

pub(crate) async fn for_dir(dir: &Path) -> Result<Runtime, RuntimeError> {
    let runtimes = RUNTIMES.get().ok_or(RuntimeError::Unavailable)?;
    let env = tokio::fs::read_to_string(dir.join("server.env"))
        .await
        .unwrap_or_default();
    match kind_from_env(&env) {
        RuntimeKind::Process => Ok(Runtime::Process(runtimes.process.clone())),
        RuntimeKind::Container => container(),
        RuntimeKind::PackOnly => Err(RuntimeError::PackOnly),
    }
}

fn kind_from_env(env: &str) -> RuntimeKind {
    match crate::api::utils::EnvFile::parse(env).get("RUNTIME") {
        Some("process") => RuntimeKind::Process,
        Some("pack_only") => RuntimeKind::PackOnly,
        _ => RuntimeKind::Container,
    }
}

/// El servidor de `dest_dir` es solo un pack, sin nada que ejecutar.
pub(crate) async fn is_pack_only(dest_dir: &std::path::Path) -> bool {
    let env = tokio::fs::read_to_string(dest_dir.join("server.env"))
        .await
        .unwrap_or_default();
    kind_from_env(&env) == RuntimeKind::PackOnly
}

/// Falla con `Unavailable` si el modo pedido no se puede usar en este agente.
pub(crate) fn require(kind: RuntimeKind) -> Result<(), RuntimeError> {
    match kind {
        RuntimeKind::Container => container().map(|_| ()),
        RuntimeKind::Process | RuntimeKind::PackOnly => Ok(()),
    }
}

/// Arrancar (o quitar) un servidor toma la lectura; copiar o restaurar mundos,
/// la escritura. Así ningún servidor arranca mientras se tocan sus archivos.
static WORLDS: RwLock<()> = RwLock::const_new(());

/// Reserva los mundos para una copia o restauración.
pub(crate) fn lock_worlds() -> Result<RwLockWriteGuard<'static, ()>, RuntimeError> {
    WORLDS.try_write().map_err(|_| {
        RuntimeError::Other(
            "hay un servidor arrancando u otra copia en curso: espera a que termine".into(),
        )
    })
}

/// Garantiza que no hay copias ni restauraciones mientras viva el guard.
pub(crate) fn worlds_in_use() -> Result<RwLockReadGuard<'static, ()>, RuntimeError> {
    WORLDS.try_read().map_err(|_| {
        RuntimeError::Other(
            "hay una copia o restauración de mundo en curso: espera a que termine".into(),
        )
    })
}

// Serializa la comprobación y el lanzamiento hasta que el runtime registre el proceso.
static STARTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn check_port(id: &str) -> Result<(), RuntimeError> {
    let root = &RUNTIMES.get().ok_or(RuntimeError::Unavailable)?.root;
    let env = tokio::fs::read_to_string(root.join(id).join("server.env"))
        .await
        .map_err(|e| RuntimeError::Other(format!("No pude leer server.env: {e}")))?;
    let port = crate::api::utils::EnvFile::parse(&env)
        .get("SERVER_PORT")
        .unwrap_or("25565")
        .parse::<u16>()
        .map_err(|_| RuntimeError::Other("Puerto inválido".into()))?;
    let peers = crate::docker::discovery::port_peers(root, id, port)
        .map_err(|e| RuntimeError::Other(format!("No pude comprobar el puerto: {e}")))?;
    for peer in peers {
        if matches!(
            for_server(&peer).await?.status(&peer).await,
            ServerStatus::Running | ServerStatus::Restarting
        ) {
            return Err(RuntimeError::Other(format!(
                "Detené {peer} antes de iniciar {id}. Ambos usan el puerto {port}."
            )));
        }
    }
    Ok(())
}

pub(crate) async fn start(id: &str) -> Result<(), RuntimeError> {
    let _worlds = worlds_in_use()?;
    let _start = STARTS.lock().await;
    let runtime = for_server(id).await?;
    check_port(id).await?;
    runtime.start(id).await
}

pub(crate) async fn stop(id: &str) -> Result<(), RuntimeError> {
    for_server(id).await?.stop(id).await
}

pub(crate) async fn kill(id: &str) -> Result<(), RuntimeError> {
    for_server(id).await?.kill(id).await
}

pub(crate) async fn restart(id: &str) -> Result<(), RuntimeError> {
    let _worlds = worlds_in_use()?;
    let _start = STARTS.lock().await;
    let runtime = for_server(id).await?;
    check_port(id).await?;
    runtime.restart(id).await
}

/// Crea el entorno de ejecución del servidor (contenedor, etc.) a partir de su tipo.
pub(crate) async fn prepare(
    id: &str,
    dir: &Path,
    server_type: &str,
    mc_version: &str,
) -> Result<(), RuntimeError> {
    let spec = ServerSpec {
        id,
        dir,
        java_major: java_major(server_type, mc_version),
    };
    for_server(id).await?.prepare(&spec).await
}

pub(crate) async fn is_running(id: &str) -> bool {
    match for_server(id).await {
        Ok(runtime) => runtime.status(id).await == ServerStatus::Running,
        Err(_) => false,
    }
}

/// Runtime de contenedores, o `Unavailable` si no hay podman ni docker.
pub(crate) fn container() -> Result<Runtime, RuntimeError> {
    RUNTIMES
        .get()
        .and_then(|r| r.container)
        .map(Runtime::Container)
        .ok_or(RuntimeError::Unavailable)
}

/// Scripts del stack (`start-podman.sh`...): solo tienen sentido con contenedores.
pub(crate) async fn run_stack_script(script: &str) -> Result<(), RuntimeError> {
    container()?;
    let _worlds = worlds_in_use()?;
    let root = RUNTIMES.get().map(|r| r.root.clone()).unwrap_or_default();
    ContainerRuntime::run_stack_script(&root, script).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_has_a_spanish_message_and_its_own_event() {
        let event = RuntimeError::Unavailable.to_event("x: ");
        match event {
            ServerEvent::RuntimeUnavailable { message } => {
                assert!(message.contains("podman") && message.contains("Java directo"));
            }
            other => panic!("evento inesperado: {other:?}"),
        }
    }

    #[test]
    fn other_errors_keep_the_context_prefix() {
        let err = RuntimeError::CommandFailed {
            program: "podman",
            action: "start".into(),
            id: "srv".into(),
            detail: "boom".into(),
        };
        match err.to_event("srv: ") {
            ServerEvent::Error { message } => {
                assert_eq!(message, "srv: podman start falló para 'srv': boom");
            }
            other => panic!("evento inesperado: {other:?}"),
        }
    }

    #[test]
    fn anyhow_errors_are_downcast_to_unavailable() {
        let error = anyhow::Error::new(RuntimeError::Unavailable);
        assert!(matches!(
            error_event(&error, ""),
            ServerEvent::RuntimeUnavailable { .. }
        ));
        assert!(matches!(
            error_event(&anyhow::anyhow!("otro"), "ctx: "),
            ServerEvent::Error { .. }
        ));
    }

    #[test]
    fn runtime_kind_is_read_from_server_env() {
        assert_eq!(kind_from_env("RUNTIME=\"process\"\n"), RuntimeKind::Process);
        assert_eq!(
            kind_from_env("RUNTIME=\"container\"\n"),
            RuntimeKind::Container
        );
        // Servidores anteriores a esta clave.
        assert_eq!(
            kind_from_env("SERVER_TYPE=\"paper\"\n"),
            RuntimeKind::Container
        );
        assert_eq!(kind_from_env(""), RuntimeKind::Container);
    }

    #[tokio::test]
    async fn nothing_starts_while_worlds_are_locked() {
        let lock = lock_worlds().unwrap();
        for result in [start("srv").await, restart("srv").await] {
            assert!(result.unwrap_err().to_string().contains("restauración"));
        }
        assert!(lock_worlds().is_err());
        drop(lock);
        assert!(lock_worlds().is_ok());
    }

    #[test]
    fn java_major_follows_server_type_and_version() {
        assert_eq!(java_major("velocity", "1.8"), 25);
        assert_eq!(java_major("paper", "1.12.2"), 8);
        assert_eq!(java_major("neoforge", "1.21.1"), 21);
    }
}
