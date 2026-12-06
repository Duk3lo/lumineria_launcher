use crate::config::AppConfig;
use crate::error::LauncherError;
use serde_json::Value;
use std::sync::OnceLock;

static CONFIG: OnceLock<AppConfig> = OnceLock::new();
static HTTP: OnceLock<reqwest::Client> = OnceLock::new();
static DOWNLOAD: OnceLock<reqwest::Client> = OnceLock::new();

fn config() -> &'static AppConfig {
    CONFIG.get_or_init(AppConfig::from_env)
}

/// Primer espejo configurado (compatibilidad con código que usa una sola URL).
pub fn modpacks_api_url() -> &'static str {
    modpacks_api_urls()
        .first()
        .map(String::as_str)
        .unwrap_or_default()
}

/// Todos los espejos del índice de modpacks, en orden de preferencia.
pub fn modpacks_api_urls() -> &'static [String] {
    &config().modpacks_api_urls
}

/// Orden en que se prueban los espejos. Un `saved` propio del usuario va primero; si es
/// uno de los espejos de siempre (lo escribió una versión anterior como valor por defecto)
/// se respeta el orden configurado, para que un espejo caído no retrase a los demás.
pub fn mirror_order(saved: Option<&str>, mirrors: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(mirrors.len() + 1);
    if let Some(saved) = saved
        .map(str::trim)
        .filter(|s| !s.is_empty() && !mirrors.iter().any(|m| m == s))
    {
        out.push(saved.to_string());
    }
    for mirror in mirrors {
        if !out.iter().any(|u| u == mirror) {
            out.push(mirror.clone());
        }
    }
    out
}

/// Descarga un JSON probando cada URL en orden. Si una petición falla (red,
/// timeout, HTTP no 2xx o JSON inválido) se pasa a la siguiente; solo devuelve
/// error si fallan todas, mencionando el último.
pub async fn fetch_json_from_mirrors(
    client: &reqwest::Client,
    urls: &[String],
) -> Result<Value, LauncherError> {
    let mut errors: Vec<String> = Vec::new();
    for url in urls {
        match fetch_json(client, url).await {
            Ok(value) => return Ok(value),
            Err(e) => {
                eprintln!("[net] espejo no disponible: {url}: {e}");
                errors.push(format!("{url} → {e}"));
            }
        }
    }
    if errors.is_empty() {
        errors.push("no hay espejos configurados".into());
    }
    Err(LauncherError::Network(format!(
        "Ningún espejo del catálogo respondió. {}",
        errors.join(" | ")
    )))
}

/// El error de `reqwest` con toda su cadena de causas (DNS, TLS, conexión rechazada…).
fn error_chain(e: &dyn std::error::Error) -> String {
    let mut text = e.to_string();
    let mut source = e.source();
    while let Some(cause) = source {
        text.push_str(&format!(": {cause}"));
        source = cause.source();
    }
    text
}

async fn fetch_json(client: &reqwest::Client, url: &str) -> Result<Value, String> {
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Sin conexión: {}", error_chain(&e)))?;
    if !response.status().is_success() {
        return Err(format!(
            "El servidor respondió con error: {}",
            response.status()
        ));
    }
    response
        .json::<Value>()
        .await
        .map_err(|e| format!("JSON inválido: {e}"))
}

pub fn http_client() -> &'static reqwest::Client {
    HTTP.get_or_init(|| {
        let cfg = config();
        reqwest::Client::builder()
            .connect_timeout(cfg.connect_timeout)
            .timeout(cfg.http_timeout)
            .build()
            .expect("no se pudo construir el cliente HTTP")
    })
}

pub fn download_client() -> &'static reqwest::Client {
    DOWNLOAD.get_or_init(|| {
        let cfg = config();
        reqwest::Client::builder()
            .connect_timeout(cfg.connect_timeout)
            .timeout(cfg.download_timeout)
            .build()
            .expect("no se pudo construir el cliente de descargas")
    })
}

#[tauri::command]
pub async fn check_url_reachable(url: String) -> bool {
    match http_client().get(&url).send().await {
        Ok(resp) => resp.status().is_success(),
        Err(_) => false,
    }
}

/// Misma ruta del pack en cada espejo: si `url` cuelga de la carpeta de un espejo
/// (la del `modpacks.json`), devuelve primero `url` y después la ruta equivalente en los demás.
pub fn pack_url_candidates(url: &str, mirrors: &[String]) -> Vec<String> {
    let bases: Vec<&str> = mirrors
        .iter()
        .filter_map(|m| m.trim().rsplit_once('/').map(|(base, _)| base))
        .collect();
    let mut out = vec![url.to_string()];
    let Some(rest) = bases
        .iter()
        .find_map(|base| url.strip_prefix(base).filter(|r| r.starts_with('/')))
    else {
        return out;
    };
    for base in &bases {
        let candidate = format!("{base}{rest}");
        if !out.contains(&candidate) {
            out.push(candidate);
        }
    }
    out
}

/// Primera URL del pack que responde, probando la original y luego los espejos.
#[tauri::command]
pub async fn resolve_pack_url(url: String) -> Option<String> {
    for candidate in pack_url_candidates(&url, modpacks_api_urls()) {
        if check_url_reachable(candidate.clone()).await {
            return Some(candidate);
        }
    }
    None
}

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

pub trait HideConsoleExt {
    fn hide_console(&mut self) -> &mut Self;
}

#[cfg(target_os = "windows")]
impl HideConsoleExt for std::process::Command {
    fn hide_console(&mut self) -> &mut Self {
        use std::os::windows::process::CommandExt;
        self.creation_flags(CREATE_NO_WINDOW);
        self
    }
}

#[cfg(target_os = "windows")]
impl HideConsoleExt for tokio::process::Command {
    fn hide_console(&mut self) -> &mut Self {
        self.creation_flags(CREATE_NO_WINDOW);
        self
    }
}

#[cfg(not(target_os = "windows"))]
impl HideConsoleExt for std::process::Command {
    fn hide_console(&mut self) -> &mut Self {
        self
    }
}

#[cfg(not(target_os = "windows"))]
impl HideConsoleExt for tokio::process::Command {
    fn hide_console(&mut self) -> &mut Self {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn el_pack_se_busca_tambien_en_los_otros_espejos() {
        let mirrors = urls(&[
            "https://a.io/packs/modpacks.json",
            "https://b.org/modpacks.json",
        ]);
        assert_eq!(
            pack_url_candidates("https://a.io/packs/kondra/pack.toml", &mirrors),
            [
                "https://a.io/packs/kondra/pack.toml",
                "https://b.org/kondra/pack.toml"
            ]
        );
        assert_eq!(
            pack_url_candidates("https://otro.net/x/pack.toml", &mirrors),
            ["https://otro.net/x/pack.toml"]
        );
    }

    #[test]
    fn el_pack_de_pages_se_encuentra_tambien_en_raw() {
        let mirrors = default_mirrors();
        let found = pack_url_candidates(
            "https://duk3lo.github.io/lumineria-packs/kondra/pack.toml",
            &mirrors,
        );
        assert!(found.contains(
            &"https://raw.githubusercontent.com/Duk3lo/lumineria-packs/main/kondra/pack.toml"
                .to_string()
        ));
    }

    /// Prueba real contra internet: `cargo test -p lumineria_launcher -- --ignored catalogo_real`.
    #[tokio::test]
    #[ignore = "usa la red"]
    async fn catalogo_real_con_el_espejo_caido_primero() {
        let mut mirrors = vec!["https://lumineria.duckdns.org/modpacks.json".to_string()];
        mirrors.extend(default_mirrors());
        let t = std::time::Instant::now();
        let json = fetch_json_from_mirrors(http_client(), &mirrors).await;
        eprintln!("tardó {:?}", t.elapsed());
        assert!(json.unwrap().get("kondra-creations").is_some());
    }

    fn default_mirrors() -> Vec<String> {
        crate::config::DEFAULT_MODPACKS_API_URLS
            .iter()
            .map(|u| u.to_string())
            .collect()
    }

    fn urls(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn client() -> reqwest::Client {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap()
    }

    /// Sirve una única respuesta HTTP en localhost y devuelve su URL.
    async fn serve_once(status: &'static str, body: &'static str) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });
        format!("http://{addr}/modpacks.json")
    }

    /// Puerto cerrado: la conexión se rechaza de inmediato.
    fn dead_url() -> String {
        "http://127.0.0.1:9/modpacks.json".to_string()
    }

    #[test]
    fn orden_pone_el_guardado_primero_sin_duplicar() {
        let mirrors = urls(&["https://a/m.json", "https://b/m.json"]);
        assert_eq!(
            mirror_order(Some("https://b/m.json"), &mirrors),
            mirrors,
            "un espejo de siempre no pasa por delante de los demás"
        );
        assert_eq!(
            mirror_order(Some("https://propio/m.json"), &mirrors)[0],
            "https://propio/m.json"
        );
        assert_eq!(
            mirror_order(Some("  https://c/m.json "), &mirrors),
            urls(&["https://c/m.json", "https://a/m.json", "https://b/m.json"])
        );
    }

    #[test]
    fn orden_ignora_guardado_vacio_o_ausente() {
        let mirrors = urls(&["https://a/m.json", "https://b/m.json"]);
        assert_eq!(mirror_order(None, &mirrors), mirrors);
        assert_eq!(mirror_order(Some("   "), &mirrors), mirrors);
    }

    #[tokio::test]
    async fn fallback_pasa_al_siguiente_espejo_si_falla_el_primero() {
        let good = serve_once("200 OK", r#"{"pack":1}"#).await;
        let value = fetch_json_from_mirrors(&client(), &[dead_url(), good])
            .await
            .unwrap();
        assert_eq!(value["pack"], 1);
    }

    #[tokio::test]
    async fn fallback_pasa_al_siguiente_si_http_no_es_2xx_o_json_invalido() {
        let http_500 = serve_once("500 Internal Server Error", "{}").await;
        let bad_json = serve_once("200 OK", "{no es json").await;
        let good = serve_once("200 OK", r#"{"ok":true}"#).await;
        let value = fetch_json_from_mirrors(&client(), &[http_500, bad_json, good])
            .await
            .unwrap();
        assert_eq!(value["ok"], true);
    }

    #[tokio::test]
    async fn fallback_falla_si_todos_fallan_con_el_ultimo_error() {
        let err = fetch_json_from_mirrors(&client(), &[dead_url(), dead_url()])
            .await
            .unwrap_err();
        match err {
            LauncherError::Network(msg) => {
                assert!(msg.contains("Ningún espejo"), "{msg}");
                assert!(msg.contains("Sin conexión"), "{msg}");
            }
            other => panic!("error inesperado: {other:?}"),
        }
    }
}
