use crate::core::agent_client;
use crate::core::last_connection::{self, RestoredConnection, SystemKeyring};
use crate::core::state::AppState;
use crate::error::ManagerError;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_shell::ShellExt;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishConfig {
    pub ssh_host: Option<String>,
    pub remote_base: String,
    pub domain: String,
    /// Solo agente local: dirección donde servir la web pública
    /// (`--public-bind`, p. ej. 0.0.0.0:8443). `None` = no servirla.
    #[serde(default)]
    pub public_bind: Option<String>,
    /// Solo agente local: dominio para HTTPS automático (`--acme-domain`).
    #[serde(default)]
    pub acme_domain: Option<String>,
    #[serde(default)]
    pub acme_email: Option<String>,
    /// `usuario/repositorio` de GitHub Pages. El token nunca se guarda aquí: vive en el agente.
    #[serde(default)]
    pub github_repo: Option<String>,
}

impl Default for PublishConfig {
    fn default() -> Self {
        Self {
            ssh_host: None,
            remote_base: "~/lumineria".to_string(),
            domain: "http://localhost".to_string(),
            public_bind: None,
            acme_domain: None,
            acme_email: None,
            github_repo: None,
        }
    }
}
fn publish_config_path(app: &AppHandle) -> Result<std::path::PathBuf, ManagerError> {
    let dir = app.path().app_config_dir()?;
    std::fs::create_dir_all(&dir)?;
    Ok(dir.join("publish_config.json"))
}

#[tauri::command]
pub async fn load_publish_config(app: AppHandle) -> Result<PublishConfig, ManagerError> {
    let path = publish_config_path(&app)?;
    if !path.exists() {
        return Ok(PublishConfig::default());
    }
    let data = std::fs::read_to_string(&path)?;
    Ok(serde_json::from_str(&data)?)
}

fn non_empty(value: Option<String>) -> Option<String> {
    value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Valida los ajustes de la web pública del agente local antes de guardarlos;
/// el agente los recibe como flags al arrancar.
fn validate_local_web(cfg: &PublishConfig) -> Result<(), ManagerError> {
    if cfg.github_repo.is_some() && cfg.ssh_host.is_some() {
        return Err(ManagerError::InvalidInput(
            "Elige un solo destino: GitHub Pages o un VPS por SSH (deja el host SSH vacío).".into(),
        ));
    }
    if let Some(bind) = &cfg.public_bind {
        bind.parse::<std::net::SocketAddr>().map_err(|_| {
            ManagerError::InvalidInput(format!(
                "Dirección pública inválida: '{bind}' (ej: 0.0.0.0:8443)"
            ))
        })?;
    }
    if let Some(domain) = &cfg.acme_domain {
        if cfg.public_bind.is_none() {
            return Err(ManagerError::InvalidInput(
                "El dominio HTTPS requiere una dirección pública.".into(),
            ));
        }
        let valid = domain.contains('.')
            && domain
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
        if !valid {
            return Err(ManagerError::InvalidInput(format!(
                "Dominio inválido: '{domain}' (ej: lumineria.duckdns.org)"
            )));
        }
    }
    if cfg.acme_email.is_some() && cfg.acme_domain.is_none() {
        return Err(ManagerError::InvalidInput(
            "El email de Let's Encrypt requiere un dominio HTTPS.".into(),
        ));
    }
    Ok(())
}

// Tauri entrega cada campo como argumento propio; agruparlos en un struct cambiaría
// el contrato `invoke` con el frontend sin aportar nada.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn save_publish_config(
    app: AppHandle,
    ssh_host: Option<String>,
    remote_base: String,
    domain: String,
    public_bind: Option<String>,
    acme_domain: Option<String>,
    acme_email: Option<String>,
    github_repo: Option<String>,
) -> Result<(), ManagerError> {
    let path = publish_config_path(&app)?;
    let cfg = PublishConfig {
        ssh_host,
        remote_base,
        domain,
        public_bind: non_empty(public_bind),
        acme_domain: non_empty(acme_domain),
        acme_email: non_empty(acme_email),
        github_repo: non_empty(github_repo),
    };
    validate_local_web(&cfg)?;
    let json = serde_json::to_string_pretty(&cfg)?;
    Ok(std::fs::write(&path, json)?)
}

fn last_connection_path(app: &AppHandle) -> Result<std::path::PathBuf, ManagerError> {
    let dir = app.path().app_config_dir()?;
    std::fs::create_dir_all(&dir)?;
    Ok(dir.join("last_connection.json"))
}

#[tauri::command]
pub async fn load_last_connection(
    app: AppHandle,
) -> Result<Option<RestoredConnection>, ManagerError> {
    let path = last_connection_path(&app)?;
    // El llavero bloquea (puede pedir desbloqueo): fuera del hilo async.
    tauri::async_runtime::spawn_blocking(move || last_connection::load(&path, &SystemKeyring))
        .await?
}

/// Devuelve `false` si la URL tenía token y no se pudo guardar en el llavero.
#[tauri::command]
pub async fn save_last_connection(
    app: AppHandle,
    mode: String,
    folder: Option<String>,
    url: Option<String>,
) -> Result<bool, ManagerError> {
    let path = last_connection_path(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        last_connection::save(&path, &SystemKeyring, mode, folder, url)
    })
    .await?
}

#[tauri::command]
pub async fn pick_folder(app: AppHandle) -> Result<Option<String>, ManagerError> {
    let folder = app.dialog().file().blocking_pick_folder();
    Ok(folder.map(|f| f.to_string()))
}

/// Carpeta de servidores que se usa si no se elige otra: `~/Lumineria/servidores`.
/// Se crea si no existe.
#[tauri::command]
pub async fn default_server_folder(app: AppHandle) -> Result<String, ManagerError> {
    let dir = app.path().home_dir()?.join("Lumineria").join("servidores");
    std::fs::create_dir_all(&dir)?;
    Ok(dir.to_string_lossy().into_owned())
}

fn agent_pid_path(app: &AppHandle) -> Result<std::path::PathBuf, ManagerError> {
    let dir = app.path().app_config_dir()?;
    std::fs::create_dir_all(&dir)?;
    Ok(dir.join("local_agent.pid"))
}

/// Mata un agente huérfano de una sesión anterior (p. ej. tras un cierre
/// forzado), pero solo si el PID guardado sigue siendo un `lumineria-agent`:
/// el PID puede haberse reutilizado por otro proceso.
#[cfg(windows)]
fn kill_stale_agent(pid_path: &std::path::Path) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Ok(pid_str) = std::fs::read_to_string(pid_path) else {
        return;
    };
    let Ok(pid) = pid_str.trim().parse::<u32>() else {
        return;
    };
    // Los dos filtros se exigen a la vez: sin coincidencia no termina nada.
    if let Err(e) = std::process::Command::new("taskkill")
        .args(["/F", "/FI", &format!("PID eq {pid}")])
        .args(["/FI", "IMAGENAME eq lumineria-agent.exe"])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
    {
        eprintln!("[Agente Local] no pude terminar el agente anterior ({pid}): {e}");
    }
}

#[cfg(not(windows))]
fn kill_stale_agent(pid_path: &std::path::Path) {
    let Ok(pid_str) = std::fs::read_to_string(pid_path) else {
        return;
    };
    let Ok(pid) = pid_str.trim().parse::<u32>() else {
        return;
    };
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
    if comm.trim() != "lumineria-agent" {
        return;
    }
    if let Err(e) = std::process::Command::new("kill")
        .arg(pid.to_string())
        .status()
    {
        eprintln!("[Agente Local] no pude terminar el agente anterior ({pid}): {e}");
    }
}

#[tauri::command]
pub async fn start_local_agent(
    app: AppHandle,
    state: State<'_, AppState>,
    root_path: String,
) -> Result<String, ManagerError> {
    if !std::path::Path::new(&root_path).is_dir() {
        return Err(ManagerError::InvalidInput(format!(
            "La carpeta registrada ya no existe: {root_path}"
        )));
    }

    // Se cierra a propósito la conexión anterior: que el agente muera no es una caída.
    drop(state.connection.lock().await.take());
    let pid_path = agent_pid_path(&app)?;
    let mut local_agent = state.local_agent.lock().await;
    match local_agent.take() {
        Some(child) => {
            if let Err(e) = child.kill() {
                eprintln!("[Agente Local] no pude terminar el agente anterior: {e}");
            }
        }
        None => kill_stale_agent(&pid_path),
    }

    let port = "127.0.0.1:8756";
    let publish_cfg = load_publish_config(app.clone()).await?;
    let token = generate_token();

    let mut args = vec![
        "serve".to_string(),
        "--root".to_string(),
        root_path.clone(),
        "--bind".to_string(),
        port.to_string(),
        "--vps-remote-base".to_string(),
        publish_cfg.remote_base.clone(),
        "--domain".to_string(),
        publish_cfg.domain.clone(),
    ];
    if let Some(host) = &publish_cfg.ssh_host {
        args.push("--vps-ssh-host".to_string());
        args.push(host.clone());
    }
    let optional_flags = [
        ("--github-repo", &publish_cfg.github_repo),
        ("--public-bind", &publish_cfg.public_bind),
        ("--acme-domain", &publish_cfg.acme_domain),
        ("--acme-email", &publish_cfg.acme_email),
    ];
    for (flag, value) in optional_flags {
        if let Some(value) = value {
            args.push(flag.to_string());
            args.push(value.clone());
        }
    }

    let sidecar = app
        .shell()
        .sidecar("lumineria-agent")?
        .args(args)
        .envs(HashMap::from([(
            "LUMINERIA_TOKEN".to_string(),
            token.clone(),
        )]));
    let (mut rx, child) = sidecar.spawn()?;
    std::fs::write(&pid_path, child.pid().to_string())?;
    *local_agent = Some(child);
    drop(local_agent);

    tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            match event {
                tauri_plugin_shell::process::CommandEvent::Stdout(l) => {
                    println!("[Agente Local] {}", String::from_utf8_lossy(&l))
                }
                tauri_plugin_shell::process::CommandEvent::Stderr(l) => {
                    eprintln!("[Agente Local ERROR] {}", String::from_utf8_lossy(&l))
                }
                _ => {}
            }
        }
    });

    Ok(format!("ws://{port}/ws?token={token}"))
}

fn generate_token() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 24];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

#[tauri::command]
pub async fn connect_agent(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    url: String,
) -> Result<(), ManagerError> {
    let mut last_err = String::new();
    for _ in 0..15 {
        match agent_client::connect(app.clone(), url.clone()).await {
            Ok(conn) => {
                *state.connection.lock().await = Some(conn);
                return Ok(());
            }
            Err(agent_client::ConnectError::Incompatible(msg)) => {
                return Err(ManagerError::IncompatibleAgent(msg))
            }
            Err(agent_client::ConnectError::Network(e)) => {
                last_err = e.to_string();
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            }
        }
    }
    Err(ManagerError::ConnectFailed(last_err))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(bind: Option<&str>, domain: Option<&str>, email: Option<&str>) -> PublishConfig {
        PublishConfig {
            public_bind: bind.map(String::from),
            acme_domain: domain.map(String::from),
            acme_email: email.map(String::from),
            ..PublishConfig::default()
        }
    }

    #[test]
    fn local_web_settings_are_validated() {
        assert!(validate_local_web(&cfg(None, None, None)).is_ok());
        assert!(validate_local_web(&cfg(
            Some("0.0.0.0:8443"),
            Some("lumineria.duckdns.org"),
            Some("a@b.org")
        ))
        .is_ok());
        assert!(validate_local_web(&cfg(Some("8443"), None, None)).is_err());
        assert!(validate_local_web(&cfg(None, Some("lumineria.duckdns.org"), None)).is_err());
        assert!(validate_local_web(&cfg(Some("0.0.0.0:8443"), Some("mal dominio"), None)).is_err());
        assert!(validate_local_web(&cfg(Some("0.0.0.0:8443"), None, Some("a@b.org"))).is_err());
    }

    #[test]
    fn old_config_files_still_load() {
        let old = r#"{"ssh_host":null,"remote_base":"~/lumineria","domain":"http://localhost"}"#;
        let cfg: PublishConfig = serde_json::from_str(old).unwrap();
        assert_eq!(cfg.public_bind, None);
    }
}
