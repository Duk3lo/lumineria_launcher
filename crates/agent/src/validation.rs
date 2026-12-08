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
    if id == "." || id == ".." || id == crate::trash::TRASH_DIR || id == crate::backups::BACKUPS_DIR
    {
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

/// Valida un id de proyecto o versión de Modrinth: acaba en URLs y en argumentos de packwiz.
pub fn validate_modrinth_id(id: &str) -> Result<(), AgentError> {
    if !lumineria_common::mrpack::is_valid_modrinth_id(id) {
        return Err(AgentError::invalid(format!(
            "id de Modrinth inválido: '{id}'"
        )));
    }
    Ok(())
}

/// Valida el nombre de una copia de seguridad: acaba siendo un nombre de archivo.
pub fn validate_backup_name(name: &str) -> Result<(), AgentError> {
    let valid = name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !valid {
        return Err(AgentError::invalid(format!(
            "nombre de copia inválido: '{name}' (hasta 64 letras, números, '-', '_' o '.'; empieza por letra o número)"
        )));
    }
    Ok(())
}

/// Valida el nombre de un `.jar` subido al pack: un único componente de ruta
/// que acaba en `.jar` (sin distinguir mayúsculas) y sin caracteres de control.
pub fn validate_jar_filename(name: &str) -> Result<(), AgentError> {
    validate_filename(name, ".jar")
}

/// Igual que [`validate_jar_filename`], para el `.zip` de un datapack.
pub fn validate_zip_filename(name: &str) -> Result<(), AgentError> {
    validate_filename(name, ".zip")
}

fn validate_filename(name: &str, ext: &str) -> Result<(), AgentError> {
    let valid = name.len() <= 255
        && !name.starts_with('.')
        && !name.contains(['/', '\\', ':'])
        && !name.contains("..")
        && !name.chars().any(char::is_control)
        && name.to_ascii_lowercase().ends_with(ext)
        && name.len() > ext.len();
    if !valid {
        return Err(AgentError::invalid(format!(
            "nombre de {ext} inválido: '{name}' (solo un nombre de archivo que acabe en {ext})"
        )));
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
            ".backups",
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
    fn backup_names_cannot_be_paths() {
        for name in [
            "", "..", "../x", "/etc", "a/b", "a\\b", ".oculta", "-rf", "a b", "á",
        ] {
            assert!(validate_backup_name(name).is_err(), "{name:?}");
        }
        assert!(validate_backup_name(&"a".repeat(65)).is_err());
        assert!(validate_backup_name("antes-del-evento_1.2").is_ok());
    }

    #[test]
    fn jar_filename_must_be_a_plain_jar_name() {
        for name in [
            "",
            ".jar",
            ".oculto.jar",
            "../x.jar",
            "a/b.jar",
            "a\\b.jar",
            "x.zip",
            "x.jar.exe",
            "a\nb.jar",
            "c:x.jar",
        ] {
            assert!(
                validate_jar_filename(name).is_err(),
                "debería rechazar {name:?}"
            );
        }
        for name in ["sodium-0.5.jar", "Mod_1+2.JAR"] {
            assert!(
                validate_jar_filename(name).is_ok(),
                "debería aceptar {name:?}"
            );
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
