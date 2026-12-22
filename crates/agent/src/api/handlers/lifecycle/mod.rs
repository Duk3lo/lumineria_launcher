//! Ciclo de vida de los servidores: creación, actualización, recreación y borrado.

mod auto_update;
mod container;
mod create;
mod mode;
pub(crate) use mode::change_mode;
mod update;

pub(crate) use auto_update::auto_update_server;
pub(crate) use container::{delete_server, recreate_container};
pub(crate) use create::create_server;
pub(crate) use update::update_server_request;

/// Contenido de `server.env` del servidor `id`; `None` si no se puede leer.
pub(super) async fn read_server_env(root: &std::path::Path, id: &str) -> Option<String> {
    tokio::fs::read_to_string(root.join(id).join("server.env"))
        .await
        .ok()
}

/// Valor de `clave` en un `server.env` leído con `read_server_env`. Gana la
/// última línea `CLAVE=`; se quitan todas las comillas y los espacios.
pub(super) fn env_value(content: &str, clave: &str) -> Option<String> {
    let prefijo = format!("{clave}=");
    content
        .lines()
        .filter(|line| line.starts_with(&prefijo))
        .filter_map(|line| line.split('=').nth(1))
        .map(|valor| valor.replace('"', "").trim().to_string())
        .next_back()
}

#[cfg(test)]
mod tests {
    use super::env_value;

    #[test]
    fn env_value_takes_last_line_and_strips_quotes() {
        let env = "MC_VERSION=1.20.1\nSERVER_TYPE=\"paper\"\nMC_VERSION=\"1.21.1\"\n";
        assert_eq!(env_value(env, "MC_VERSION").as_deref(), Some("1.21.1"));
        assert_eq!(env_value(env, "SERVER_TYPE").as_deref(), Some("paper"));
        assert_eq!(env_value(env, "MAX_RAM"), None);
    }
}
