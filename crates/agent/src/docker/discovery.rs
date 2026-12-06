use crate::api::utils::EnvFile;
use crate::runtime::{self, ServerRuntime};
use anyhow::{Context, Result};
use protocol::{ServerInfo, ServerStatus};
use std::path::Path;

pub async fn discover(root: &Path) -> Result<Vec<ServerInfo>> {
    let mut out = scan(root)?;
    for server in &mut out {
        server.status = match runtime::for_server(&server.id).await {
            Ok(runtime) => runtime.status(&server.id).await,
            Err(_) => ServerStatus::Unknown,
        };
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// Servidores de la carpeta raíz, sin consultar su estado.
fn scan(root: &Path) -> Result<Vec<ServerInfo>> {
    let mut out = Vec::new();

    for entry in
        std::fs::read_dir(root).with_context(|| format!("no pude leer {}", root.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let env_path = path.join("server.env");
        if !env_path.exists() {
            continue;
        }

        let folder_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();

        let env = parse_env_file(&env_path)?;
        let container_id = sanitize_container_name(&folder_name);

        out.push(ServerInfo {
            id: container_id,
            display_name: env
                .get("SERVER_NAME")
                .map(str::to_string)
                .unwrap_or(folder_name),
            server_type: env.get("SERVER_TYPE").unwrap_or_default().to_string(),
            port: env
                .get("SERVER_PORT")
                .and_then(|p| p.parse().ok())
                .unwrap_or(25565),
            mc_version: env
                .get("MC_VERSION")
                .or_else(|| env.get("SERVER_MC_VERSION"))
                .unwrap_or_default()
                .to_string(),
            mod_source: env.get("MOD_SOURCE").unwrap_or("requirements").to_string(),
            status: ServerStatus::Unknown,
            pack_only: env.get("RUNTIME") == Some("pack_only"),
            icon: read_icon(&path),
        });
    }
    Ok(out)
}

/// Máximo que se envía por tarjeta; un icono de 64x64 pesa unos pocos KB.
const MAX_ICON_BYTES: u64 = 64 * 1024;

fn read_icon(server_dir: &Path) -> Option<String> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let path = server_dir.join("server-icon.png");
    if std::fs::metadata(&path).ok()?.len() > MAX_ICON_BYTES {
        return None;
    }
    std::fs::read(&path).ok().map(|b| STANDARD.encode(b))
}

fn parse_env_file(path: &Path) -> Result<EnvFile> {
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("no pude leer {}", path.display()))?;
    Ok(EnvFile::parse(&content))
}

pub fn sanitize_container_name(folder: &str) -> String {
    let cleaned: String = folder
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    // Podman exige que el nombre empiece por alfanumérico; además así nunca
    // sale `.`, `..` ni algo que empiece por `-`.
    let trimmed = cleaned
        .trim_start_matches(|c: char| !c.is_ascii_alphanumeric())
        .trim_end_matches('_');
    if trimmed.is_empty() {
        "server".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn is_port_registered(root: &Path, port: u16) -> Result<bool> {
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let env_path = path.join("server.env");
        if !env_path.exists() {
            continue;
        }
        let env = parse_env_file(&env_path)?;
        if let Some(p) = env.get("SERVER_PORT").and_then(|p| p.parse::<u16>().ok()) {
            if p == port {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::sanitize_container_name;
    use crate::validation::validate_server_id;

    #[test]
    fn sanitized_names_are_valid_ids() {
        for (input, expected) in [
            ("survival-1", "survival-1"),
            ("Mi Servidor", "Mi_Servidor"),
            ("..", "server"),
            (".", "server"),
            ("", "server"),
            ("../etc", "etc"),
            ("-rf", "rf"),
            ("_.hidden_", "hidden"),
        ] {
            let name = sanitize_container_name(input);
            assert_eq!(name, expected, "entrada {input:?}");
            assert!(
                validate_server_id(&name).is_ok(),
                "{name:?} debería ser válido"
            );
        }
    }
}
