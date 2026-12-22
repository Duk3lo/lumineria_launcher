//! Modo Java directo: el servidor corre como proceso hijo del agente
//! (`java -jar ...` o el `run.sh`/`run.bat` de Forge y NeoForge), con la consola
//! por stdin y la salida en los logs y en el stream.

use super::{JavaJob, RuntimeError, ServerSpec};
use crate::api::utils::EnvFile;
use protocol::ServerStatus;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{broadcast, mpsc, watch};

/// Tiempo que se espera tras `stop` antes de matar el proceso.
const STOP_TIMEOUT: Duration = Duration::from_secs(60);
/// Líneas de consola que se recuerdan para quien se suscribe tarde.
const RING_LINES: usize = 500;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Consola de un servidor: últimas líneas, canal en vivo y fichero de log.
struct LogHub {
    live: broadcast::Sender<String>,
    ring: Mutex<VecDeque<String>>,
    file: Mutex<Option<mpsc::UnboundedSender<String>>>,
}

impl LogHub {
    fn new() -> Self {
        Self {
            live: broadcast::channel(1024).0,
            ring: Mutex::new(VecDeque::new()),
            file: Mutex::new(None),
        }
    }

    fn emit(&self, line: String) {
        {
            let mut ring = lock(&self.ring);
            if ring.len() == RING_LINES {
                ring.pop_front();
            }
            ring.push_back(line.clone());
        }
        if let Some(file) = lock(&self.file).as_ref() {
            let _ = file.send(line.clone());
        }
        let _ = self.live.send(line);
    }

    fn tail(&self, n: usize) -> Vec<String> {
        let ring = lock(&self.ring);
        ring.iter()
            .skip(ring.len().saturating_sub(n))
            .cloned()
            .collect()
    }
}

/// Proceso en marcha.
struct Proc {
    pid: u32,
    stdin: mpsc::UnboundedSender<String>,
    exited: watch::Receiver<bool>,
    stop_command: &'static str,
}

struct Inner {
    /// `<root>/.lumineria`: Java descargado y estado de los procesos.
    state_dir: PathBuf,
    root: PathBuf,
    stop_timeout: Duration,
    running: Mutex<HashMap<String, Arc<Proc>>>,
    /// Servidores que están preparándose para arrancar (descargando Java).
    starting: Mutex<HashSet<String>>,
    hubs: Mutex<HashMap<String, Arc<LogHub>>>,
}

#[derive(Clone)]
pub(crate) struct ProcessRuntime {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for ProcessRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProcessRuntime").finish_non_exhaustive()
    }
}

/// Cómo se lanza el servidor, deducido de `start.sh`.
#[derive(Debug, PartialEq, Eq)]
enum Launch {
    Jar(String),
    /// `run.sh` / `run.bat` de Forge y NeoForge modernos.
    Script,
}

/// Lee de `start.sh` (que escriben los instaladores) qué hay que ejecutar.
fn parse_start_script(content: &str) -> Option<Launch> {
    for line in content.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if let Some(pos) = tokens.iter().position(|t| *t == "-jar") {
            if let Some(jar) = tokens.get(pos + 1) {
                return Some(Launch::Jar((*jar).to_string()));
            }
        }
        if tokens.windows(2).any(|w| w[0] == "sh" && w[1] == "run.sh") {
            return Some(Launch::Script);
        }
    }
    None
}

/// `1G`, `512M`...: solo cifras y una unidad, para no colar opciones de la JVM.
fn valid_ram(value: &str) -> bool {
    let Some(unit) = value.chars().last() else {
        return false;
    };
    let digits = &value[..value.len() - unit.len_utf8()];
    "kKmMgG".contains(unit) && !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
}

impl ProcessRuntime {
    pub(crate) fn new(root: &Path) -> Self {
        Self::with_stop_timeout(root, STOP_TIMEOUT)
    }

    fn with_stop_timeout(root: &Path, stop_timeout: Duration) -> Self {
        Self {
            inner: Arc::new(Inner {
                state_dir: root.join(".lumineria"),
                root: root.to_path_buf(),
                stop_timeout,
                running: Mutex::new(HashMap::new()),
                starting: Mutex::new(HashSet::new()),
                hubs: Mutex::new(HashMap::new()),
            }),
        }
    }

    fn hub(&self, id: &str) -> Arc<LogHub> {
        lock(&self.inner.hubs)
            .entry(id.to_string())
            .or_insert_with(|| Arc::new(LogHub::new()))
            .clone()
    }

    fn running(&self, id: &str) -> Option<Arc<Proc>> {
        lock(&self.inner.running).get(id).cloned()
    }

    fn is_starting(&self, id: &str) -> bool {
        lock(&self.inner.starting).contains(id)
    }

    fn pid_file(&self, id: &str) -> PathBuf {
        self.inner
            .state_dir
            .join("processes")
            .join(format!("{id}.json"))
    }

    fn server_dir(&self, id: &str) -> PathBuf {
        self.inner.root.join(id)
    }

    pub(crate) async fn prepare(&self, _spec: &ServerSpec<'_>) -> Result<(), RuntimeError> {
        Ok(())
    }

    pub(crate) async fn status(&self, id: &str) -> ServerStatus {
        if self.running(id).is_some() {
            ServerStatus::Running
        } else if self.is_starting(id) {
            ServerStatus::Restarting
        } else if self.server_dir(id).is_dir() {
            ServerStatus::Stopped
        } else {
            ServerStatus::Missing
        }
    }

    /// Descarga Java si hace falta y devuelve el ejecutable.
    async fn ensure_java(&self, major: u32, hub: Option<&LogHub>) -> Result<PathBuf, RuntimeError> {
        let major = u8::try_from(major)
            .map_err(|_| RuntimeError::Other(format!("versión de Java no válida: {major}")))?;
        let mut last_notified = 0u64;
        let result = lumineria_common::java::download::ensure_java(
            crate::api::utils::http_client(),
            major,
            &self.inner.state_dir,
            |done, total| {
                let Some(total) = total.filter(|t| *t > 0) else {
                    return;
                };
                let pct = done * 100 / total;
                if pct >= last_notified + 10 || (pct == 100 && last_notified != 100) {
                    last_notified = pct;
                    let line = format!("☕ Descargando Java {major}: {pct}%");
                    tracing::info!("{line}");
                    if let Some(hub) = hub {
                        hub.emit(line);
                    }
                }
            },
        )
        .await;
        result.map_err(|e| RuntimeError::Other(format!("no pude preparar Java {major}: {e:#}")))
    }

    /// Construye el comando que lanza el servidor.
    async fn launch_command(
        &self,
        id: &str,
        hub: &LogHub,
    ) -> Result<(Command, &'static str), RuntimeError> {
        let dir = self.server_dir(id);
        let env_text = tokio::fs::read_to_string(dir.join("server.env"))
            .await
            .map_err(|e| RuntimeError::Other(format!("no pude leer server.env de '{id}': {e}")))?;
        let env = EnvFile::parse(&env_text);
        let server_type = env.get("SERVER_TYPE").unwrap_or("paper");
        let mc_version = env.get("MC_VERSION").unwrap_or("latest");
        let min_ram = env.get("MIN_RAM").unwrap_or("1G");
        let max_ram = env.get("MAX_RAM").unwrap_or("4G");
        if !valid_ram(min_ram) || !valid_ram(max_ram) {
            return Err(RuntimeError::Other(format!(
                "RAM inválida en server.env ({min_ram} / {max_ram}): usa valores como 2G o 512M"
            )));
        }

        let start_sh = tokio::fs::read_to_string(dir.join("start.sh"))
            .await
            .map_err(|_| {
                RuntimeError::Other("falta start.sh: reinstala el motor del servidor".into())
            })?;
        let launch = parse_start_script(&start_sh).ok_or_else(|| {
            RuntimeError::Other("no entiendo start.sh: reinstala el motor del servidor".into())
        })?;

        let java = self
            .ensure_java(super::java_major(server_type, mc_version), Some(hub))
            .await?;
        let nogui = server_type != "velocity";
        let mut cmd = match launch {
            Launch::Jar(jar) => {
                let mut cmd = Command::new(&java);
                cmd.arg(format!("-Xms{min_ram}"))
                    .arg(format!("-Xmx{max_ram}"))
                    .arg("-jar")
                    .arg(jar);
                if nogui {
                    cmd.arg("nogui");
                }
                cmd
            }
            Launch::Script => script_command(&dir, nogui),
        };
        cmd.current_dir(&dir);
        prepend_java_to_path(&mut cmd, &java);
        let stop = if server_type == "velocity" {
            "end"
        } else {
            "stop"
        };
        Ok((cmd, stop))
    }

    pub(crate) async fn start(&self, id: &str) -> Result<(), RuntimeError> {
        if self.running(id).is_some() {
            return Ok(());
        }
        if !lock(&self.inner.starting).insert(id.to_string()) {
            return Err(RuntimeError::Other(format!(
                "'{id}' ya se está iniciando, espera un momento"
            )));
        }
        let hub = self.hub(id);
        let result = async {
            let (cmd, stop) = self.launch_command(id, &hub).await?;
            self.spawn(id, cmd, stop).await
        }
        .await;
        lock(&self.inner.starting).remove(id);
        result
    }

    /// Lanza `cmd` como proceso del servidor `id` y empieza a recoger su salida.
    async fn spawn(
        &self,
        id: &str,
        mut cmd: Command,
        stop_command: &'static str,
    ) -> Result<(), RuntimeError> {
        let hub = self.hub(id);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(false);
        detach_from_agent_group(&mut cmd);
        let mut child = cmd.spawn().map_err(|source| RuntimeError::Spawn {
            program: "java",
            source,
        })?;
        let pid = child.id().ok_or_else(|| {
            RuntimeError::Other("el proceso terminó antes de poder controlarlo".into())
        })?;

        if let Some(stdout) = child.stdout.take() {
            forward_lines(stdout, hub.clone());
        }
        if let Some(stderr) = child.stderr.take() {
            forward_lines(stderr, hub.clone());
        }
        let (stdin_tx, mut stdin_rx) = mpsc::unbounded_channel::<String>();
        if let Some(mut stdin) = child.stdin.take() {
            tokio::spawn(async move {
                while let Some(line) = stdin_rx.recv().await {
                    if stdin
                        .write_all(format!("{line}\n").as_bytes())
                        .await
                        .is_err()
                        || stdin.flush().await.is_err()
                    {
                        break;
                    }
                }
            });
        }
        *lock(&hub.file) = Some(spawn_log_file(self.server_dir(id).join("logs")));

        let (exit_tx, exit_rx) = watch::channel(false);
        let proc = Arc::new(Proc {
            pid,
            stdin: stdin_tx,
            exited: exit_rx,
            stop_command,
        });
        lock(&self.inner.running).insert(id.to_string(), proc.clone());
        self.write_pid_file(id, pid).await;
        hub.emit(format!("▶ Servidor iniciado (pid {pid})"));

        let runtime = self.clone();
        let id = id.to_string();
        tokio::spawn(async move {
            let status = child.wait().await;
            {
                let mut running = lock(&runtime.inner.running);
                // Si ya arrancó otra instancia con el mismo id, no se pisa.
                if running.get(&id).is_some_and(|p| Arc::ptr_eq(p, &proc)) {
                    running.remove(&id);
                }
            }
            let _ = tokio::fs::remove_file(runtime.pid_file(&id)).await;
            let detail = match status {
                Ok(s) => format!("código {}", s.code().map_or("?".into(), |c| c.to_string())),
                Err(e) => format!("error: {e}"),
            };
            runtime
                .hub(&id)
                .emit(format!("■ El proceso terminó ({detail})"));
            let _ = exit_tx.send(true);
        });
        Ok(())
    }

    async fn write_pid_file(&self, id: &str, pid: u32) {
        let path = self.pid_file(id);
        let content = serde_json::json!({ "pid": pid, "server": id }).to_string();
        let result = async {
            if let Some(parent) = path.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            tokio::fs::write(&path, content).await
        }
        .await;
        if let Err(e) = result {
            tracing::warn!("no pude guardar el estado del proceso de '{id}': {e}");
        }
    }

    /// Pide la parada limpia por consola y, pasado el timeout, mata el árbol de procesos.
    pub(crate) async fn stop(&self, id: &str) -> Result<(), RuntimeError> {
        let Some(proc) = self.running(id) else {
            return Ok(());
        };
        self.hub(id)
            .emit(format!("⏸ Deteniendo (comando '{}')...", proc.stop_command));
        let _ = proc.stdin.send(proc.stop_command.to_string());
        let mut exited = proc.exited.clone();
        if wait_exit(&mut exited, self.inner.stop_timeout).await {
            return Ok(());
        }
        self.hub(id)
            .emit("⚠ No se detuvo a tiempo: se fuerza el cierre".to_string());
        kill_tree(proc.pid, true).await;
        if wait_exit(&mut exited, Duration::from_secs(10)).await {
            Ok(())
        } else {
            Err(RuntimeError::Other(format!(
                "no pude detener '{id}' (pid {})",
                proc.pid
            )))
        }
    }

    /// Mata el árbol de procesos sin esperar al cierre ordenado.
    pub(crate) async fn kill(&self, id: &str) -> Result<(), RuntimeError> {
        let Some(proc) = self.running(id) else {
            return Ok(());
        };
        self.hub(id)
            .emit("Forzando el cierre (kill)...".to_string());
        kill_tree(proc.pid, true).await;
        let mut exited = proc.exited.clone();
        if wait_exit(&mut exited, Duration::from_secs(10)).await {
            Ok(())
        } else {
            Err(RuntimeError::Other(format!(
                "no pude matar '{id}' (pid {})",
                proc.pid
            )))
        }
    }

    pub(crate) async fn restart(&self, id: &str) -> Result<(), RuntimeError> {
        self.stop(id).await?;
        self.start(id).await
    }

    pub(crate) async fn send_command(&self, id: &str, command: &str) -> Result<(), RuntimeError> {
        let proc = self.running(id).ok_or_else(|| {
            RuntimeError::Other(
                "El servidor está detenido, iníciálo antes de mandar comandos.".into(),
            )
        })?;
        proc.stdin
            .send(command.to_string())
            .map_err(|_| RuntimeError::Other("la consola del servidor ya no está abierta".into()))
    }

    pub(crate) async fn stream_logs(
        &self,
        id: &str,
        tail: u32,
        tx: mpsc::UnboundedSender<String>,
    ) -> Result<(), RuntimeError> {
        let hub = self.hub(id);
        // Suscribirse antes de leer el histórico: puede repetir una línea, nunca perderla.
        let mut live = hub.live.subscribe();
        let mut lines = hub.tail(tail as usize);
        if lines.is_empty() && tail > 0 {
            lines = last_lines_of_latest_log(&self.server_dir(id), tail as usize).await;
        }
        for line in lines {
            if tx.send(line).is_err() {
                return Ok(());
            }
        }
        let mut tick = tokio::time::interval(Duration::from_millis(500));
        loop {
            tokio::select! {
                received = live.recv() => match received {
                    Ok(line) => {
                        if tx.send(line).is_err() {
                            return Ok(());
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return Ok(()),
                },
                _ = tick.tick() => {
                    if self.running(id).is_none() && !self.is_starting(id) {
                        while let Ok(line) = live.try_recv() {
                            let _ = tx.send(line);
                        }
                        return Ok(());
                    }
                }
                _ = tx.closed() => return Ok(()),
            }
        }
    }

    pub(crate) async fn remove(&self, id: &str) -> Result<(), RuntimeError> {
        self.stop(id).await?;
        lock(&self.inner.hubs).remove(id);
        let _ = tokio::fs::remove_file(self.pid_file(id)).await;
        Ok(())
    }

    pub(crate) async fn run_java(&self, job: &JavaJob<'_>) -> Result<Output, RuntimeError> {
        let java = self.ensure_java(job.java_major, None).await?;
        let mut cmd = Command::new(&java);
        cmd.args(job.args).current_dir(job.dir).stdin(Stdio::null());
        hide_window(&mut cmd);
        cmd.output().await.map_err(|source| RuntimeError::Spawn {
            program: "java",
            source,
        })
    }

    /// Cierra los procesos que dejó una ejecución anterior del agente (no se
    /// puede recuperar su consola) para no dejar servidores huérfanos.
    pub(crate) async fn reap_orphans(&self) {
        let dir = self.inner.state_dir.join("processes");
        let Ok(mut entries) = tokio::fs::read_dir(&dir).await else {
            return;
        };
        while let Ok(Some(entry)) = entries.next_entry().await {
            let path = entry.path();
            let pid = tokio::fs::read(&path)
                .await
                .ok()
                .and_then(|raw| serde_json::from_slice::<serde_json::Value>(&raw).ok())
                .and_then(|v| v["pid"].as_u64())
                .and_then(|p| u32::try_from(p).ok());
            if let Some(pid) = pid {
                if looks_like_server_process(pid).await {
                    tracing::warn!("cerrando el servidor huérfano con pid {pid}");
                    kill_tree(pid, false).await;
                    for _ in 0..30 {
                        if !process_alive(pid).await {
                            break;
                        }
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                    if process_alive(pid).await {
                        kill_tree(pid, true).await;
                    }
                }
            }
            let _ = tokio::fs::remove_file(&path).await;
        }
    }

    /// Detiene todos los servidores en marcha (cierre ordenado del agente).
    pub(crate) async fn stop_all(&self) {
        let ids: Vec<String> = lock(&self.inner.running).keys().cloned().collect();
        let stops = ids.iter().map(|id| self.stop(id));
        for (id, result) in ids.iter().zip(futures_util::future::join_all(stops).await) {
            if let Err(e) = result {
                tracing::warn!("no pude detener '{id}' al salir: {e}");
            }
        }
    }
}

/// Espera a que el proceso termine; `false` si se agota el tiempo.
async fn wait_exit(exited: &mut watch::Receiver<bool>, timeout: Duration) -> bool {
    matches!(
        tokio::time::timeout(timeout, exited.wait_for(|e| *e)).await,
        Ok(Ok(_))
    )
}

fn forward_lines<R>(reader: R, hub: Arc<LogHub>)
where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            hub.emit(line);
        }
    });
}

/// Escribe la consola en `<logs>/agent-console.log` (el anterior pasa a `.old`).
fn spawn_log_file(logs_dir: PathBuf) -> mpsc::UnboundedSender<String> {
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    tokio::spawn(async move {
        if tokio::fs::create_dir_all(&logs_dir).await.is_err() {
            return;
        }
        let path = logs_dir.join("agent-console.log");
        let _ = tokio::fs::rename(&path, logs_dir.join("agent-console.log.old")).await;
        let Ok(mut file) = tokio::fs::File::create(&path).await else {
            return;
        };
        while let Some(line) = rx.recv().await {
            if file
                .write_all(format!("{line}\n").as_bytes())
                .await
                .is_err()
            {
                break;
            }
        }
    });
    tx
}

async fn last_lines_of_latest_log(dir: &Path, n: usize) -> Vec<String> {
    let Ok(text) = tokio::fs::read_to_string(dir.join("logs").join("latest.log")).await else {
        return Vec::new();
    };
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..]
        .iter()
        .map(|l| (*l).to_string())
        .collect()
}

/// `run.sh` en Unix, `run.bat` en Windows.
fn script_command(dir: &Path, nogui: bool) -> Command {
    let mut cmd;
    if cfg!(windows) {
        cmd = Command::new("cmd");
        cmd.arg("/C").arg(dir.join("run.bat"));
    } else {
        cmd = Command::new("sh");
        cmd.arg("run.sh");
    }
    if nogui {
        cmd.arg("nogui");
    }
    cmd
}

/// Los scripts de Forge llaman a `java` del PATH: se pone delante el Java elegido.
fn prepend_java_to_path(cmd: &mut Command, java: &Path) {
    let Some(bin_dir) = java.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return;
    };
    let mut paths = vec![bin_dir.to_path_buf()];
    if let Some(current) = std::env::var_os("PATH") {
        paths.extend(std::env::split_paths(&current));
    }
    if let Ok(joined) = std::env::join_paths(paths) {
        cmd.env("PATH", joined);
    }
}

/// El servidor va en su propio grupo/consola para poder matar todo su árbol y
/// para que Ctrl-C en el agente no le llegue sin pasar por la parada limpia.
fn detach_from_agent_group(cmd: &mut Command) {
    #[cfg(unix)]
    cmd.process_group(0);
    #[cfg(windows)]
    {
        // CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP
        cmd.creation_flags(0x0800_0000 | 0x0000_0200);
    }
}

fn hide_window(cmd: &mut Command) {
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    #[cfg(not(windows))]
    let _ = cmd;
}

async fn run_quiet(program: &str, args: &[&str]) -> Option<Output> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    hide_window(&mut cmd);
    cmd.output().await.ok()
}

/// Termina el proceso `pid` y sus hijos (sin señales Unix en Windows: `taskkill`).
async fn kill_tree(pid: u32, force: bool) {
    let pid_text = pid.to_string();
    if cfg!(windows) {
        let mut args = vec!["/PID", &pid_text, "/T"];
        if force {
            args.push("/F");
        }
        run_quiet("taskkill", &args).await;
    } else {
        // Es líder de su grupo (process_group(0)): `-pid` alcanza a todo el grupo.
        let group = format!("-{pid}");
        let signal = if force { "-KILL" } else { "-TERM" };
        run_quiet("kill", &[signal, "--", &group]).await;
    }
}

async fn process_alive(pid: u32) -> bool {
    let pid_text = pid.to_string();
    if cfg!(windows) {
        let filter = format!("PID eq {pid}");
        run_quiet("tasklist", &["/FI", &filter, "/NH", "/FO", "CSV"])
            .await
            .is_some_and(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\"")))
    } else {
        run_quiet("kill", &["-0", &pid_text])
            .await
            .is_some_and(|o| o.status.success())
    }
}

/// Evita matar un proceso ajeno si el pid se reutilizó: debe ser Java o su script.
async fn looks_like_server_process(pid: u32) -> bool {
    if !process_alive(pid).await {
        return false;
    }
    let pid_text = pid.to_string();
    let text = if cfg!(windows) {
        let filter = format!("PID eq {pid}");
        run_quiet("tasklist", &["/FI", &filter, "/NH", "/FO", "CSV"]).await
    } else {
        run_quiet("ps", &["-p", &pid_text, "-o", "args="]).await
    };
    text.is_some_and(|o| {
        let text = String::from_utf8_lossy(&o.stdout).to_lowercase();
        text.contains("java") || text.contains("run.sh") || text.contains("cmd.exe")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_script_is_parsed_for_jar_and_run_sh() {
        let jar = "#!/bin/sh\ncd /data\njava -Xms1G -Xmx4G -jar paper-1.21.jar nogui <&3 &\n";
        assert_eq!(
            parse_start_script(jar),
            Some(Launch::Jar("paper-1.21.jar".into()))
        );
        let velocity = "java -Xms1G -Xmx1G -jar velocity.jar <&3 &";
        assert_eq!(
            parse_start_script(velocity),
            Some(Launch::Jar("velocity.jar".into()))
        );
        let forge = "#!/bin/sh\ncd /data\nsh run.sh nogui <&3 &\n";
        assert_eq!(parse_start_script(forge), Some(Launch::Script));
        assert_eq!(parse_start_script("echo hola"), None);
    }

    #[test]
    fn ram_values_are_validated() {
        for ok in ["1G", "512M", "2g", "4096m"] {
            assert!(valid_ram(ok), "{ok}");
        }
        for bad in ["", "G", "1", "1G -XX:+Foo", "-1G", "1 G", "1T"] {
            assert!(!valid_ram(bad), "{bad:?}");
        }
    }

    #[test]
    fn log_hub_keeps_only_the_last_lines() {
        let hub = LogHub::new();
        for i in 0..(RING_LINES + 10) {
            hub.emit(format!("l{i}"));
        }
        assert_eq!(
            hub.tail(2),
            vec![
                format!("l{}", RING_LINES + 8),
                format!("l{}", RING_LINES + 9)
            ]
        );
        assert_eq!(hub.tail(10_000).len(), RING_LINES);
    }

    #[tokio::test]
    async fn missing_server_dir_reports_missing_status() {
        let root = tempfile::tempdir().unwrap();
        let rt = ProcessRuntime::new(root.path());
        assert_eq!(rt.status("nada").await, ServerStatus::Missing);
        std::fs::create_dir(root.path().join("srv")).unwrap();
        assert_eq!(rt.status("srv").await, ServerStatus::Stopped);
        // Parar un servidor que no corre no es un error.
        rt.stop("srv").await.unwrap();
        assert!(rt.send_command("srv", "list").await.is_err());
    }

    #[cfg(unix)]
    mod unix {
        use super::*;

        fn shell(script: &str) -> Command {
            let mut cmd = Command::new("sh");
            cmd.arg("-c").arg(script);
            cmd
        }

        async fn wait_status(rt: &ProcessRuntime, id: &str, want: ServerStatus) {
            for _ in 0..100 {
                if rt.status(id).await == want {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            panic!("el estado de {id} no llegó a {want:?}");
        }

        #[tokio::test]
        #[ignore = "Usa un registro global de runtimes aislado"]
        async fn puerto_compartido_concurrente() {
            use crate::runtime::{check_port, Runtimes, RUNTIMES, STARTS};
            let root = tempfile::tempdir().unwrap();
            for id in ["uno", "dos"] {
                let dir = root.path().join(id);
                std::fs::create_dir(&dir).unwrap();
                std::fs::write(
                    dir.join("server.env"),
                    "SERVER_PORT=25565\nRUNTIME=process\n",
                )
                .unwrap();
            }
            let rt = ProcessRuntime::new(root.path());
            RUNTIMES
                .set(Runtimes {
                    root: root.path().to_owned(),
                    container: None,
                    process: rt.clone(),
                })
                .unwrap();
            let launch = |id| {
                let rt = rt.clone();
                async move {
                    let _guard = STARTS.lock().await;
                    check_port(id).await?;
                    rt.spawn(id, shell("read line"), "stop").await
                }
            };
            let (a, b) = tokio::join!(launch("uno"), launch("dos"));
            assert_ne!(a.is_ok(), b.is_ok());
            let (running, waiting) = if a.is_ok() {
                ("uno", "dos")
            } else {
                ("dos", "uno")
            };
            assert!(check_port(waiting)
                .await
                .unwrap_err()
                .to_string()
                .contains(running));
            rt.stop(running).await.unwrap();
            launch(waiting).await.unwrap();
            rt.stop(waiting).await.unwrap();
        }

        #[tokio::test]
        async fn console_roundtrip_and_clean_stop() {
            let root = tempfile::tempdir().unwrap();
            std::fs::create_dir(root.path().join("srv")).unwrap();
            let rt = ProcessRuntime::new(root.path());
            // Un "servidor" que repite lo que recibe y sale con `stop`.
            let script =
                "echo listo; while read l; do echo \"got:$l\"; [ \"$l\" = stop ] && exit 0; done";
            rt.spawn("srv", shell(script), "stop").await.unwrap();
            assert_eq!(rt.status("srv").await, ServerStatus::Running);
            assert!(rt.pid_file("srv").exists());

            let (tx, mut rx) = mpsc::unbounded_channel();
            let streaming = rt.clone();
            let task = tokio::spawn(async move { streaming.stream_logs("srv", 100, tx).await });

            rt.send_command("srv", "hola").await.unwrap();
            let mut seen = Vec::new();
            while !seen.iter().any(|l: &String| l == "got:hola") {
                let line = tokio::time::timeout(Duration::from_secs(5), rx.recv())
                    .await
                    .expect("sin respuesta de la consola")
                    .expect("stream cerrado");
                seen.push(line);
            }

            rt.stop("srv").await.unwrap();
            assert_eq!(rt.status("srv").await, ServerStatus::Stopped);
            wait_status(&rt, "srv", ServerStatus::Stopped).await;
            assert!(!rt.pid_file("srv").exists());
            tokio::time::timeout(Duration::from_secs(5), task)
                .await
                .expect("el stream no terminó")
                .unwrap()
                .unwrap();

            let log =
                std::fs::read_to_string(root.path().join("srv/logs/agent-console.log")).unwrap();
            assert!(log.contains("got:hola"), "{log}");
        }

        #[tokio::test]
        async fn stuck_process_is_killed_after_the_timeout() {
            let root = tempfile::tempdir().unwrap();
            std::fs::create_dir(root.path().join("srv")).unwrap();
            let rt = ProcessRuntime::with_stop_timeout(root.path(), Duration::from_millis(300));
            // Ignora `stop` y SIGTERM: solo el KILL al grupo lo para.
            rt.spawn("srv", shell("trap '' TERM; sleep 30 & wait"), "stop")
                .await
                .unwrap();
            let pid = rt.running("srv").unwrap().pid;
            rt.stop("srv").await.unwrap();
            assert_eq!(rt.status("srv").await, ServerStatus::Stopped);
            assert!(!process_alive(pid).await);
        }

        #[tokio::test]
        async fn orphans_from_a_previous_run_are_reaped() {
            let root = tempfile::tempdir().unwrap();
            let rt = ProcessRuntime::new(root.path());
            // Un proceso con "java" en su línea de comandos, líder de su grupo.
            let mut cmd = Command::new("bash");
            cmd.arg("-c").arg("exec -a java-fake sleep 30");
            cmd.stdin(Stdio::null()).stdout(Stdio::null());
            detach_from_agent_group(&mut cmd);
            let mut child = cmd.spawn().unwrap();
            let pid = child.id().unwrap();
            // Quien lo lanzó lo recoge al morir (como haría init con un huérfano real).
            let reaper = tokio::spawn(async move { child.wait().await });
            rt.write_pid_file("srv", pid).await;

            rt.reap_orphans().await;
            let _ = tokio::time::timeout(Duration::from_secs(5), reaper).await;
            assert!(!process_alive(pid).await);
            assert!(!rt.pid_file("srv").exists());
        }
    }
}
