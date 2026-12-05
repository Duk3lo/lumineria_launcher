//! Ciclo de vida de los servidores: creación, actualización, recreación y borrado.

mod auto_update;
mod container;
mod create;
mod update;

pub(crate) use auto_update::auto_update_server;
pub(crate) use container::{delete_server, recreate_container};
pub(crate) use create::create_server;
pub(crate) use update::update_server_request;
