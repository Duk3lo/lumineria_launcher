use crate::error::AgentError;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

/// Cliente HTTP compartido (reutiliza el pool de conexiones entre llamadas).
pub(crate) fn http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(reqwest::Client::new)
}

/// Contenido de un `server.env`: líneas `CLAVE=valor`, sin comentarios ni vacías.
#[derive(Debug, Default)]
pub(crate) struct EnvFile {
    values: HashMap<String, String>,
}

impl EnvFile {
    pub(crate) fn parse(content: &str) -> Self {
        let mut values = HashMap::new();
        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            values.insert(key.trim().to_string(), unquote(value.trim()).to_string());
        }
        Self { values }
    }

    pub(crate) fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }
}

/// Quita un par de comillas (simples o dobles) que envuelvan el valor.
fn unquote(value: &str) -> &str {
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|v| v.strip_suffix(quote))
        {
            return inner;
        }
    }
    value
}

pub(crate) fn expand_tilde(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(path)
}

pub(crate) fn normalize_base_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if is_raw_ip_or_localhost(trimmed) {
        format!("http://{trimmed}")
    } else {
        format!("https://{trimmed}")
    }
}

pub(crate) fn is_raw_ip_or_localhost(host: &str) -> bool {
    if host == "localhost" {
        return true;
    }
    let host_without_port = host.split(':').next().unwrap_or(host);

    host_without_port.parse::<std::net::IpAddr>().is_ok()
}

pub(crate) fn base_dir_for_scope(root: &Path, id: &str, scope: protocol::FileScope) -> PathBuf {
    match scope {
        protocol::FileScope::Packwiz => root.join(id).join("packwiz"),
        protocol::FileScope::ServerRoot => root.join(id),
    }
}

pub(crate) fn safe_join(base: &Path, rel: &str) -> Result<PathBuf, AgentError> {
    let mut out = base.to_path_buf();
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(AgentError::PathNotAllowed(rel.to_string()));
            }
        }
    }
    Ok(out)
}

/// Comprueba que `path` (exista o no) quede dentro de `anchor` una vez resueltos
/// los symlinks. Se canonicaliza el ancestro existente más profundo, así que un
/// symlink dentro del servidor que apunte fuera no sirve para escapar.
pub(crate) async fn ensure_within(anchor: &Path, path: &Path) -> Result<(), AgentError> {
    let anchor =
        tokio::fs::canonicalize(anchor)
            .await
            .map_err(|source| AgentError::Unresolvable {
                path: anchor.display().to_string(),
                source,
            })?;
    let mut current = path;
    loop {
        match tokio::fs::canonicalize(current).await {
            Ok(resolved) if resolved.starts_with(&anchor) => return Ok(()),
            Ok(_) => return Err(AgentError::OutsideServer(path.display().to_string())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => match current.parent() {
                Some(parent) => current = parent,
                None => return Err(AgentError::InvalidPath(path.display().to_string())),
            },
            Err(source) => {
                return Err(AgentError::Unresolvable {
                    path: current.display().to_string(),
                    source,
                })
            }
        }
    }
}

/// Resuelve `rel` dentro del directorio del servidor `id` para el `scope` dado,
/// rechazando `..`, rutas absolutas y symlinks que apunten fuera del servidor.
pub(crate) async fn resolve_in_server(
    root: &Path,
    id: &str,
    scope: protocol::FileScope,
    rel: &str,
) -> Result<PathBuf, AgentError> {
    let path = safe_join(&base_dir_for_scope(root, id, scope), rel)?;
    ensure_within(&root.join(id), &path).await?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_file_parses_values() {
        let env = EnvFile::parse(
            "# comentario\n\nSERVER_TYPE=\"paper\"\nMC_VERSION='1.21.1'\n  MIN_RAM = 2G \nMOTD=a=b\nVACIO=\nSINIGUAL\nRARO=\"x\n",
        );
        assert_eq!(env.get("SERVER_TYPE"), Some("paper"));
        assert_eq!(env.get("MC_VERSION"), Some("1.21.1"));
        assert_eq!(env.get("MIN_RAM"), Some("2G"));
        assert_eq!(env.get("MOTD"), Some("a=b"));
        assert_eq!(env.get("VACIO"), Some(""));
        assert_eq!(env.get("RARO"), Some("\"x"));
        assert_eq!(env.get("SINIGUAL"), None);
        assert_eq!(env.get("# comentario"), None);
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lumineria-agent-test-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn resolve_in_server_rejects_traversal_and_symlink_escape() {
        let root = temp_dir("resolve");
        let server = root.join("survival-1");
        std::fs::create_dir_all(server.join("config")).unwrap();
        let outside = root.join("outside");
        std::fs::create_dir_all(&outside).unwrap();

        let resolves = |rel: &'static str| {
            let root = root.clone();
            async move {
                resolve_in_server(&root, "survival-1", protocol::FileScope::ServerRoot, rel)
                    .await
                    .is_ok()
            }
        };
        assert!(resolves("config/a.toml").await);
        assert!(resolves("nuevo/b.txt").await);
        assert!(!resolves("../outside").await);
        assert!(!resolves("/etc/passwd").await);

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, server.join("link")).unwrap();
            assert!(!resolves("link/x").await);
            assert!(!resolves("link").await);
        }

        std::fs::remove_dir_all(&root).unwrap();
    }
}
