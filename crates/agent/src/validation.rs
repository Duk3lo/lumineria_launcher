//! Validadores de entradas que llegan del cliente y acaban en rutas del disco
//! o en argumentos de `ssh`/`rsync`.

use crate::error::AgentError;
/// Valida un identificador de servidor (y por extensión una `pack_key`): debe ser
/// un único componente de ruta, sin poder escapar de su directorio padre ni
/// confundirse con una opción de línea de comandos.
pub fn validate_server_id(id: &str) -> Result<(), AgentError> {
    if id.is_empty() {
        return Err(AgentError::invalid("el id no puede estar vacío"));
    }
    if id == "." || id == ".." || id == crate::trash::TRASH_DIR {
        return Err(AgentError::invalid(format!("id inválido: '{id}'")));
    }
    if id.starts_with('-') {
        return Err(AgentError::invalid(format!(
            "el id no puede empezar por '-': '{id}'"
        )));
    }
    if id.contains(['/', '\\', ':']) {
        return Err(AgentError::invalid(format!(
            "el id no puede contener separadores de ruta: '{id}'"
        )));
    }
    if id.chars().any(char::is_control) {
        return Err(AgentError::invalid(
            "el id no puede contener caracteres de control",
        ));
    }
    Ok(())
}

/// Valida el host de `ssh`/`rsync`: alias de `~/.ssh/config`, `usuario@host`,
/// nombre DNS o IPv4. Nada que `ssh` pueda interpretar como opción.
pub fn validate_ssh_host(host: &str) -> Result<(), AgentError> {
    if host.is_empty() {
        return Err(AgentError::invalid("el host SSH no puede estar vacío"));
    }
    if host.starts_with('-') {
        return Err(AgentError::invalid(format!(
            "el host SSH no puede empezar por '-': '{host}'"
        )));
    }
    let valid = host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '@'));
    if !valid {
        return Err(AgentError::invalid(format!(
            "host SSH inválido: '{host}' (solo letras, dígitos, '.', '-', '_' y '@')"
        )));
    }
    Ok(())
}

/// Valida una ruta remota que se interpola en comandos de shell y en destinos
/// de `rsync`. Debe ser absoluta o empezar por `~/`, y solo admite un juego de
/// caracteres sin significado para la shell.
pub fn validate_remote_path(path: &str) -> Result<(), AgentError> {
    let rest = if let Some(rest) = path.strip_prefix("~/") {
        rest
    } else if path.starts_with('/') {
        path
    } else {
        return Err(AgentError::invalid(format!(
            "la ruta remota debe ser absoluta o empezar por '~/': '{path}'"
        )));
    };
    let valid = rest
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '-' | '_'));
    if !valid {
        return Err(AgentError::invalid(format!(
            "ruta remota inválida: '{path}' (solo letras, dígitos, '/', '.', '-' y '_')"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_id_rejects_dangerous_values() {
        for id in [
            "../x", "/etc", "-rf", "..", ".", "", "a/b", "a\\b", "a\nb", "c:x", ".trash",
        ] {
            assert!(validate_server_id(id).is_err(), "debería rechazar {id:?}");
        }
    }

    #[test]
    fn server_id_accepts_normal_values() {
        for id in ["survival-1", "Lobby_2", "mods.v2", "mi servidor"] {
            assert!(validate_server_id(id).is_ok(), "debería aceptar {id:?}");
        }
    }

    #[test]
    fn ssh_host_rejects_options_and_metacharacters() {
        for host in [
            "-oProxyCommand=x",
            "",
            "host;rm",
            "host name",
            "h:22",
            "a$(x)",
        ] {
            assert!(
                validate_ssh_host(host).is_err(),
                "debería rechazar {host:?}"
            );
        }
    }

    #[test]
    fn ssh_host_accepts_aliases_and_user_at_host() {
        for host in ["vps", "root@example.com", "deploy@10.0.0.2", "my_host-1"] {
            assert!(validate_ssh_host(host).is_ok(), "debería aceptar {host:?}");
        }
    }

    #[test]
    fn remote_path_rejects_quotes_and_relative_paths() {
        for path in [
            "/srv/it's",
            "~/a'b",
            "relative/dir",
            "/srv/$(id)",
            "/srv/a b",
            "/srv/a\nb",
            "~user/x",
            "",
        ] {
            assert!(
                validate_remote_path(path).is_err(),
                "debería rechazar {path:?}"
            );
        }
    }

    #[test]
    fn remote_path_accepts_absolute_and_home_paths() {
        for path in ["~/lumineria", "/var/www/html", "/srv/lumineria-data_1"] {
            assert!(
                validate_remote_path(path).is_ok(),
                "debería aceptar {path:?}"
            );
        }
    }
}
