//! Contrato del catálogo `modpacks.json`: servidor del pack y quick play.

use crate::loaders::compare_versions;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp::Ordering;

/// Puerto por defecto de Minecraft.
pub const DEFAULT_PORT: u16 = 25565;

fn default_port() -> u16 {
    DEFAULT_PORT
}

/// Servidor al que entra el launcher al pulsar "Jugar ahora".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackServer {
    pub address: String,
    #[serde(default = "default_port")]
    pub port: u16,
}

impl PackServer {
    /// Una dirección es válida si es un host simple (letras, números, `.`, `-`, `_`)
    /// que no empieza por `-`, para que nunca pueda pasar por una opción del juego.
    pub fn is_valid(&self) -> bool {
        let a = &self.address;
        !a.is_empty()
            && a.len() <= 253
            && !a.starts_with('-')
            && self.port != 0
            && a.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    }
}

/// Argumentos de juego para entrar directo a un servidor. `--quickPlayMultiplayer`
/// existe desde 1.20; antes se usan `--server` y `--port`. `None` si la dirección
/// no es válida.
pub fn quick_play_args(mc_version: &str, server: &PackServer) -> Option<Vec<String>> {
    if !server.is_valid() {
        return None;
    }
    let args = if compare_versions(mc_version, "1.20") != Ordering::Less {
        vec![
            "--quickPlayMultiplayer".to_string(),
            format!("{}:{}", server.address, server.port),
        ]
    } else {
        vec![
            "--server".to_string(),
            server.address.clone(),
            "--port".to_string(),
            server.port.to_string(),
        ]
    };
    Some(args)
}

/// Elige el pack destacado del catálogo (`featured: true`). Con varios, el de
/// clave menor, para que la elección sea estable. Devuelve `(clave, entrada)`.
pub fn pick_featured(catalog: &Value) -> Option<(&str, &Value)> {
    catalog
        .as_object()?
        .iter()
        .filter(|(_, e)| e["featured"] == true)
        .min_by_key(|(k, _)| k.as_str())
        .map(|(k, e)| (k.as_str(), e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn server(addr: &str, port: u16) -> PackServer {
        PackServer {
            address: addr.into(),
            port,
        }
    }

    #[test]
    fn quick_play_moderno_desde_1_20() {
        for v in ["1.20", "1.20.1", "1.21.1", "26.1.2"] {
            assert_eq!(
                quick_play_args(v, &server("mc.lumineria.org", 25570)).unwrap(),
                vec!["--quickPlayMultiplayer", "mc.lumineria.org:25570"],
                "{v}"
            );
        }
    }

    #[test]
    fn quick_play_antiguo_usa_server_y_port() {
        for v in ["1.19.4", "1.12.2", "1.7.10"] {
            assert_eq!(
                quick_play_args(v, &server("mc.lumineria.org", 25565)).unwrap(),
                vec!["--server", "mc.lumineria.org", "--port", "25565"],
                "{v}"
            );
        }
    }

    #[test]
    fn quick_play_rechaza_direcciones_peligrosas() {
        for a in ["", "-demo", "a b", "host:1", "a;b"] {
            assert!(
                quick_play_args("1.21.1", &server(a, 25565)).is_none(),
                "{a:?}"
            );
        }
        assert!(quick_play_args("1.21.1", &server("ok.net", 0)).is_none());
    }

    #[test]
    fn servidor_parsea_con_puerto_por_defecto() {
        let s: PackServer = serde_json::from_value(json!({"address": "a.net"})).unwrap();
        assert_eq!(s, server("a.net", DEFAULT_PORT));
    }

    #[test]
    fn pick_featured_elige_el_destacado_o_nada() {
        let cat = json!({
            "b": { "title": "B", "featured": true },
            "a": { "title": "A", "featured": false },
            "c": { "title": "C" }
        });
        assert_eq!(pick_featured(&cat).unwrap().0, "b");
        assert!(pick_featured(&json!({ "a": { "title": "A" } })).is_none());
        assert!(pick_featured(&json!([])).is_none());
    }
}
