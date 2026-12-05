pub mod config;
// installer::installer contiene los instaladores por loader; renombrarlo
// tocaría todos los imports y no aporta nada.
#[allow(clippy::module_inception)]
pub mod installer;
pub mod packwiz_db;
pub mod plugin_downloader;
