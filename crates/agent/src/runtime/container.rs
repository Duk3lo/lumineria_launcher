//! Runtime de contenedores: `podman` o, si no está, `docker` (CLI compatible).

use super::{JavaJob, RuntimeError, ServerSpec};
use protocol::ServerStatus;
use std::path::Path;
use std::process::{Output, Stdio};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;

/// Motor de contenedores detectado en el sistema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContainerEngine {
    Podman,
    Docker,
}

impl ContainerEngine {
    pub(crate) fn program(self) -> &'static str {
        match self {
            Self::Podman => "podman",
            Self::Docker => "docker",
        }
    }

    /// Busca podman y luego docker: el primero que responda a `--version`.
    pub(crate) async fn detect() -> Option<Self> {
        for engine in [Self::Podman, Self::Docker] {
            let ok = Command::new(engine.program())
                .arg("--version")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await
                .is_ok_and(|s| s.success());
            if ok {
                return Some(engine);
            }
        }
        None
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ContainerRuntime {
    engine: ContainerEngine,
}

/// Imagen de Java para una versión mayor.
pub(crate) fn java_image(java_major: u32) -> &'static str {
    match java_major {
        8 => "docker.io/library/eclipse-temurin:8-jre",
        16 | 17 => "docker.io/library/eclipse-temurin:17-jre",
        25 => "docker.io/library/eclipse-temurin:25-jre",
        _ => "docker.io/library/eclipse-temurin:21-jre",
    }
}

/// Estado del contenedor según `State.Status` de `inspect`.
pub(crate) fn parse_status(raw: &str) -> ServerStatus {
    match raw.trim() {
        "running" => ServerStatus::Running,
        "stopping" | "restarting" => ServerStatus::Restarting,
        "exited" | "created" | "stopped" | "configured" | "paused" | "removing" | "dead" => {
            ServerStatus::Stopped
        }
        _ => ServerStatus::Unknown,
    }
}

fn is_missing_container(stderr: &str) -> bool {
    let stderr = stderr.to_lowercase();
    stderr.contains("no such container")
        || stderr.contains("no container with name")
        || stderr.contains("no such object")
}

impl ContainerRuntime {
    pub(crate) fn new(engine: ContainerEngine) -> Self {
        Self { engine }
    }

    pub(crate) fn engine(&self) -> ContainerEngine {
        self.engine
    }

    fn command(&self) -> Command {
        Command::new(self.engine.program())
    }

    fn spawn_error(&self, source: std::io::Error) -> RuntimeError {
        RuntimeError::Spawn {
            program: self.engine.program(),
            source,
        }
    }

    fn failed(&self, action: &str, id: &str, out: &Output) -> RuntimeError {
        RuntimeError::CommandFailed {
            program: self.engine.program(),
            action: action.to_string(),
            id: id.to_string(),
            detail: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        }
    }

    async fn action(&self, action: &str, id: &str) -> Result<(), RuntimeError> {
        let timeout = matches!(action, "stop" | "restart").then_some(60);
        self.action_with_timeout(action, id, timeout).await
    }

    async fn action_with_timeout(
        &self,
        action: &str,
        id: &str,
        timeout: Option<u32>,
    ) -> Result<(), RuntimeError> {
        let mut cmd = self.command();
        cmd.arg(action);
        if let Some(seconds) = timeout {
            cmd.args(["-t", &seconds.to_string()]);
        }
        let out = cmd
            .arg(id)
            .stdin(Stdio::null())
            .output()
            .await
            .map_err(|e| self.spawn_error(e))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(self.failed(action, id, &out))
        }
    }

    /// Opciones para que los archivos del volumen sean del usuario actual.
    fn user_args(&self, dir: &Path) -> Vec<String> {
        match self.engine {
            ContainerEngine::Podman => vec!["--userns=keep-id".into()],
            ContainerEngine::Docker => owner_of(dir)
                .map(|(uid, gid)| vec!["--user".into(), format!("{uid}:{gid}")])
                .unwrap_or_default(),
        }
    }

    pub(crate) async fn prepare(&self, spec: &ServerSpec<'_>) -> Result<(), RuntimeError> {
        let _ = self
            .command()
            .args(["rm", "-f", spec.id])
            .stdin(Stdio::null())
            .output()
            .await;

        self.create_new(spec).await
    }

    pub(crate) async fn create_new(&self, spec: &ServerSpec<'_>) -> Result<(), RuntimeError> {
        let volume = format!("{}:/data:Z", spec.dir.display());
        let out = self
            .command()
            .args(["create", "--name", spec.id, "--network", "host"])
            .args(self.user_args(spec.dir))
            .args(["-i", "-v", &volume, "--restart", "on-failure:3"])
            .arg(java_image(spec.java_major))
            .args(["sh", "/data/start.sh"])
            .stdin(Stdio::null())
            .output()
            .await
            .map_err(|e| self.spawn_error(e))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(self.failed("create", spec.id, &out))
        }
    }

    pub(crate) async fn start(&self, id: &str) -> Result<(), RuntimeError> {
        self.action("start", id).await
    }

    pub(crate) async fn stop(&self, id: &str) -> Result<(), RuntimeError> {
        self.action("stop", id).await
    }

    /// SIGKILL inmediato al contenedor.
    pub(crate) async fn kill(&self, id: &str) -> Result<(), RuntimeError> {
        self.action_with_timeout("kill", id, None).await
    }

    pub(crate) async fn restart(&self, id: &str) -> Result<(), RuntimeError> {
        self.action("restart", id).await
    }

    pub(crate) async fn status(&self, id: &str) -> ServerStatus {
        let output = self
            .command()
            .args(["inspect", "-f", "{{.State.Status}}", id])
            .stdin(Stdio::null())
            .output()
            .await;
        match output {
            Ok(out) if out.status.success() => parse_status(&String::from_utf8_lossy(&out.stdout)),
            Ok(out) if is_missing_container(&String::from_utf8_lossy(&out.stderr)) => {
                ServerStatus::Missing
            }
            _ => ServerStatus::Unknown,
        }
    }

    pub(crate) async fn stream_logs(
        &self,
        id: &str,
        tail: u32,
        tx: mpsc::UnboundedSender<String>,
    ) -> Result<(), RuntimeError> {
        let mut child = self
            .command()
            .args(["logs", "-f", "--tail", &tail.to_string(), id])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| self.spawn_error(e))?;

        let mut tasks = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            tasks.push(forward_lines(stdout, tx.clone()));
        }
        if let Some(stderr) = child.stderr.take() {
            tasks.push(forward_lines(stderr, tx));
        }
        let _ = child.wait().await;
        for task in tasks {
            let _ = task.await;
        }
        Ok(())
    }

    pub(crate) async fn send_command(&self, id: &str, command: &str) -> Result<(), RuntimeError> {
        let out = self
            .command()
            .args([
                "exec",
                "-i",
                id,
                "sh",
                "-c",
                "echo \"$1\" > /data/console.in",
                "--",
                command,
            ])
            .stdin(Stdio::null())
            .output()
            .await
            .map_err(|e| self.spawn_error(e))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(self.failed("exec", id, &out))
        }
    }

    /// Para y quita el contenedor (los datos viven en el volumen, no se tocan).
    pub(crate) async fn remove(&self, id: &str) -> Result<(), RuntimeError> {
        let _ = self.action_with_timeout("stop", id, Some(5)).await;
        let out = self
            .command()
            .args(["rm", "-f", id])
            .stdin(Stdio::null())
            .output()
            .await
            .map_err(|e| self.spawn_error(e))?;
        if out.status.success() || is_missing_container(&String::from_utf8_lossy(&out.stderr)) {
            Ok(())
        } else {
            Err(self.failed("rm", id, &out))
        }
    }

    /// Ejecuta `java <args>` en un contenedor efímero con `job.dir` montado en `/data`.
    pub(crate) async fn run_java(&self, job: &JavaJob<'_>) -> Result<Output, RuntimeError> {
        let volume = format!("{}:/data:Z", job.dir.display());
        self.command()
            .args(["run", "--rm", "--network", "host"])
            .args(self.user_args(job.dir))
            .args(["-v", &volume, "-w", "/data"])
            .arg(java_image(job.java_major))
            .arg("java")
            .args(job.args)
            .stdin(Stdio::null())
            .output()
            .await
            .map_err(|e| self.spawn_error(e))
    }

    /// Scripts del stack (`start-podman.sh`...) de la carpeta raíz.
    pub(crate) async fn run_stack_script(root: &Path, script: &str) -> Result<(), RuntimeError> {
        let script_path = root.join(script);
        if !script_path.exists() {
            return Err(RuntimeError::Other(format!(
                "no encontré {}",
                script_path.display()
            )));
        }
        let status = Command::new("bash")
            .arg(&script_path)
            .current_dir(root)
            .status()
            .await
            .map_err(|source| RuntimeError::Spawn {
                program: "bash",
                source,
            })?;
        if status.success() {
            Ok(())
        } else {
            Err(RuntimeError::Other(format!(
                "{script} falló (código {:?})",
                status.code()
            )))
        }
    }
}

fn forward_lines<R>(reader: R, tx: mpsc::UnboundedSender<String>) -> tokio::task::JoinHandle<()>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if tx.send(line).is_err() {
                break;
            }
        }
    })
}

#[cfg(unix)]
fn owner_of(dir: &Path) -> Option<(u32, u32)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(dir).ok().map(|m| (m.uid(), m.gid()))
}

#[cfg(not(unix))]
fn owner_of(_dir: &Path) -> Option<(u32, u32)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspect_states_map_to_server_status() {
        assert_eq!(parse_status("running\n"), ServerStatus::Running);
        assert_eq!(parse_status("restarting"), ServerStatus::Restarting);
        assert_eq!(parse_status("exited"), ServerStatus::Stopped);
        assert_eq!(parse_status("dead"), ServerStatus::Stopped);
        assert_eq!(parse_status("???"), ServerStatus::Unknown);
    }

    #[test]
    fn missing_container_errors_are_recognised_for_podman_and_docker() {
        assert!(is_missing_container("Error: no such container foo"));
        assert!(is_missing_container(
            "Error: no container with name or ID \"foo\" found"
        ));
        assert!(is_missing_container("Error: No such object: foo"));
        assert!(!is_missing_container("permission denied"));
    }

    #[test]
    fn images_follow_the_java_major() {
        assert!(java_image(8).ends_with(":8-jre"));
        assert!(java_image(16).ends_with(":17-jre"));
        assert!(java_image(21).ends_with(":21-jre"));
        assert!(java_image(25).ends_with(":25-jre"));
    }
}
