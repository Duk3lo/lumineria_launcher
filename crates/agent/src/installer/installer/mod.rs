//! Instalación de motores y mods en el directorio de un servidor.

mod cache;
mod download;
mod loaders;
mod pack_sync;
mod paper;
mod scripts;

const UA: &str = "LumineriaManager/2.0 (contacto: admin@lumineria.local)";

pub use cache::init as init_cache;
pub use loaders::{install_fabric, install_mod_installer};
pub use pack_sync::sync_server_mods;
pub use paper::{install_papermc, latest_papermc_build, latest_velocity_version};
