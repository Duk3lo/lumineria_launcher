use std::env;
use std::time::Duration;

/// Espejos del índice de modpacks, en orden de preferencia (GitHub primero).
/// El de `raw.githubusercontent.com` lee el mismo repo sin necesitar GitHub Pages.
pub const DEFAULT_MODPACKS_API_URLS: &[&str] = &[
    "https://duk3lo.github.io/lumineria-packs/modpacks.json",
    "https://raw.githubusercontent.com/Duk3lo/lumineria-packs/main/modpacks.json",
    "https://lumineria.duckdns.org/modpacks.json",
];

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub modpacks_api_urls: Vec<String>,
    pub http_timeout: Duration,
    pub download_timeout: Duration,
    pub connect_timeout: Duration,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            modpacks_api_urls: default_modpacks_api_urls(),
            http_timeout: Duration::from_secs(15),
            download_timeout: Duration::from_secs(120),
            connect_timeout: Duration::from_secs(5),
        }
    }
}

fn default_modpacks_api_urls() -> Vec<String> {
    DEFAULT_MODPACKS_API_URLS
        .iter()
        .map(|u| u.to_string())
        .collect()
}

/// Separa una lista de URLs por comas, recortando espacios y descartando vacías.
pub fn parse_modpacks_api_urls(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(String::from)
        .collect()
}

/// Espejos a usar a partir del valor de `LUMINERIA_MODPACKS_API_URL`.
/// Las URLs de la variable van primero y los predeterminados quedan detrás como respaldo,
/// así una URL caída o vieja en un `.env` no deja al launcher sin catálogo.
fn modpacks_api_urls_from(raw: Option<&str>) -> Vec<String> {
    let mut urls = raw.map(parse_modpacks_api_urls).unwrap_or_default();
    for default in default_modpacks_api_urls() {
        if !urls.contains(&default) {
            urls.push(default);
        }
    }
    urls
}

impl AppConfig {
    pub fn from_env() -> Self {
        let default = Self::default();
        Self {
            modpacks_api_urls: modpacks_api_urls_from(
                env::var("LUMINERIA_MODPACKS_API_URL").ok().as_deref(),
            ),
            http_timeout: parse_secs_env("LUMINERIA_HTTP_TIMEOUT_SECS")
                .unwrap_or(default.http_timeout),
            download_timeout: parse_secs_env("LUMINERIA_DOWNLOAD_TIMEOUT_SECS")
                .unwrap_or(default.download_timeout),
            connect_timeout: parse_secs_env("LUMINERIA_CONNECT_TIMEOUT_SECS")
                .unwrap_or(default.connect_timeout),
        }
    }
}

fn parse_secs_env(key: &str) -> Option<Duration> {
    env::var(key)
        .ok()?
        .parse::<u64>()
        .ok()
        .map(Duration::from_secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsea_lista_con_comas_y_espacios() {
        assert_eq!(
            parse_modpacks_api_urls(" http://a/m.json ,http://b/m.json,  , http://c/m.json "),
            vec!["http://a/m.json", "http://b/m.json", "http://c/m.json"]
        );
    }

    #[test]
    fn valor_vacio_o_solo_separadores_no_produce_urls() {
        assert!(parse_modpacks_api_urls("").is_empty());
        assert!(parse_modpacks_api_urls(" , ,  ").is_empty());
    }

    #[test]
    fn sin_variable_o_vacia_usa_los_predeterminados() {
        let defaults = default_modpacks_api_urls();
        assert_eq!(modpacks_api_urls_from(None), defaults);
        assert_eq!(modpacks_api_urls_from(Some("  ,  ")), defaults);
        assert_eq!(modpacks_api_urls_from(Some("")), defaults);
    }

    #[test]
    fn con_variable_van_primero_y_los_predeterminados_quedan_de_respaldo() {
        let urls = modpacks_api_urls_from(Some("http://x/m.json, http://y/m.json"));
        assert_eq!(&urls[..2], ["http://x/m.json", "http://y/m.json"]);
        assert_eq!(&urls[2..], default_modpacks_api_urls());
    }

    #[test]
    fn predeterminados_empiezan_por_github() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.modpacks_api_urls.len(), 3);
        assert!(cfg.modpacks_api_urls[0].starts_with("https://duk3lo.github.io/"));
        assert!(cfg.modpacks_api_urls[1].starts_with("https://raw.githubusercontent.com/"));
        assert!(cfg.modpacks_api_urls[2].starts_with("https://lumineria.duckdns.org/"));
    }
}
