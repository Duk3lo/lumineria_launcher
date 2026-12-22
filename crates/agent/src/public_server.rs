//! Servidor HTTP(S) público opcional que sirve el web root (modpacks.json,
//! packs packwiz e imágenes) a los jugadores, en un listener separado del
//! WebSocket de control.
//!
//! Para archivos solo atiende GET/HEAD. El canje usa POST. No lista directorios, no sirve archivos ocultos ni
//! sigue symlinks que apunten fuera del web root. Con `--acme-domain` obtiene
//! y renueva el certificado con Let's Encrypt (TLS-ALPN-01) en el mismo
//! puerto.

use anyhow::{Context, Result};
use axum::{
    extract::{Request, State},
    http::{header, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    Router,
};
use futures_util::StreamExt;
use percent_encoding::percent_decode_str;
use rustls_acme::{caches::DirCache, AcmeConfig};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tower::limit::GlobalConcurrencyLimitLayer;
use tower_http::{services::ServeDir, timeout::TimeoutLayer};

/// Peticiones atendidas a la vez; el resto espera turno.
const MAX_CONCURRENT_REQUESTS: usize = 256;
/// Tiempo máximo para empezar a responder una petición.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Los índices cambian al republicar: el cliente debe revalidarlos siempre.
const CACHE_INDEX: &str = "no-cache";
/// Jars e imágenes cambian poco; si cambian, su hash en el índice manda.
const CACHE_ASSET: &str = "public, max-age=3600";

#[derive(Debug, Clone)]
pub struct AcmeOptions {
    pub domain: String,
    pub email: Option<String>,
    pub cache_dir: PathBuf,
    pub staging: bool,
}

#[derive(Debug, Clone)]
pub struct PublicServer {
    pub bind: SocketAddr,
    pub web_root: PathBuf,
    pub acme: Option<AcmeOptions>,
}

pub async fn serve(config: PublicServer) -> Result<()> {
    tokio::fs::create_dir_all(&config.web_root)
        .await
        .with_context(|| format!("no pude crear {}", config.web_root.display()))?;
    let web_root = tokio::fs::canonicalize(&config.web_root).await?;
    let app = router(web_root.clone()).into_make_service();

    match config.acme {
        None => {
            tracing::warn!(
                "🌐 Web pública en http://{} (sin TLS) sirviendo {}",
                config.bind,
                web_root.display()
            );
            axum_server::bind(config.bind).serve(app).await?;
        }
        Some(acme) => {
            tokio::fs::create_dir_all(&acme.cache_dir)
                .await
                .with_context(|| format!("no pude crear {}", acme.cache_dir.display()))?;
            let mut state = AcmeConfig::new([acme.domain.as_str()])
                .contact(acme.email.iter().map(|e| format!("mailto:{e}")))
                .cache(DirCache::new(acme.cache_dir.clone()))
                .directory_lets_encrypt(!acme.staging)
                .state();
            let acceptor = state.axum_acceptor(state.default_rustls_config());
            tokio::spawn(async move {
                while let Some(event) = state.next().await {
                    match event {
                        Ok(ok) => tracing::info!("ACME: {ok:?}"),
                        Err(e) => tracing::error!("ACME: {e:?}"),
                    }
                }
            });
            tracing::warn!(
                "🌐 Web pública en https://{} (escuchando en {}{}) sirviendo {}",
                acme.domain,
                config.bind,
                if acme.staging { ", ACME staging" } else { "" },
                web_root.display()
            );
            axum_server::bind(config.bind)
                .acceptor(acceptor)
                .serve(app)
                .await?;
        }
    }
    Ok(())
}

/// `web_root` debe estar canonicalizado.
fn router(web_root: PathBuf) -> Router {
    let files = ServeDir::new(&web_root).append_index_html_on_directories(false);
    Router::new()
        .fallback_service(files)
        .layer(middleware::from_fn_with_state(Arc::new(web_root), guard))
        .route(
            "/v1/invitaciones",
            axum::routing::post(crate::invites::redeem)
                .layer(axum::extract::DefaultBodyLimit::max(64)),
        )
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            REQUEST_TIMEOUT,
        ))
        .layer(GlobalConcurrencyLimitLayer::new(MAX_CONCURRENT_REQUESTS))
}

async fn guard(State(web_root): State<Arc<PathBuf>>, req: Request, next: Next) -> Response {
    if !matches!(*req.method(), Method::GET | Method::HEAD) {
        return (
            StatusCode::METHOD_NOT_ALLOWED,
            [(header::ALLOW, "GET, HEAD")],
        )
            .into_response();
    }
    let Some(rel) = safe_relative_path(req.uri().path()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !resolves_inside(&web_root, &rel).await {
        return StatusCode::NOT_FOUND.into_response();
    }

    let cache = cache_control_for(&rel);
    let mut response = next.run(req).await;
    if response.status().is_success() || response.status() == StatusCode::NOT_MODIFIED {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    }
    response
}

/// Decodifica la ruta de la URL y la convierte en una ruta relativa segura.
/// Rechaza `..`, segmentos ocultos (`.git`, `.packwizignore`…) y separadores
/// raros.
fn safe_relative_path(uri_path: &str) -> Option<PathBuf> {
    let decoded = percent_decode_str(uri_path).decode_utf8().ok()?;
    let mut out = PathBuf::new();
    for segment in decoded.split('/').filter(|s| !s.is_empty()) {
        if segment.starts_with('.') || segment.contains(['\\', '\0']) {
            return None;
        }
        out.push(segment);
    }
    Some(out)
}

/// El archivo pedido existe y, resolviendo symlinks, queda dentro del web root.
async fn resolves_inside(web_root: &Path, rel: &Path) -> bool {
    match tokio::fs::canonicalize(web_root.join(rel)).await {
        Ok(real) => real.starts_with(web_root),
        Err(_) => false,
    }
}

fn cache_control_for(rel: &Path) -> &'static str {
    match rel.extension().and_then(|e| e.to_str()) {
        Some("toml" | "json") => CACHE_INDEX,
        _ => CACHE_ASSET,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use tower::ServiceExt;

    async fn request(app: &Router, method: Method, uri: &str) -> Response {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .body(Body::empty())
            .unwrap();
        app.clone().oneshot(req).await.unwrap()
    }

    fn setup() -> (tempfile::TempDir, Router) {
        let dir = tempfile::tempdir().unwrap();
        let web = dir.path().join("web");
        std::fs::create_dir_all(web.join("pack/mods")).unwrap();
        std::fs::write(web.join("modpacks.json"), "{}").unwrap();
        std::fs::write(web.join("pack/mods/a.jar"), "jar").unwrap();
        std::fs::write(web.join(".packwizignore"), "_jars/").unwrap();
        std::fs::write(dir.path().join("secreto.txt"), "no").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path().join("secreto.txt"), web.join("fuera.txt"))
                .unwrap();
            std::os::unix::fs::symlink(web.join("modpacks.json"), web.join("dentro.json")).unwrap();
        }
        let app = router(web.canonicalize().unwrap());
        (dir, app)
    }

    #[tokio::test]
    async fn canje_de_pack_con_mod_propio_fuera_del_directorio_publico() {
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        use std::io::{Cursor, Write};
        use zip::write::SimpleFileOptions;
        let (_dir, app) = setup();
        let mut pack = zip::ZipWriter::new(Cursor::new(Vec::new()));
        pack.start_file("modrinth.index.json", SimpleFileOptions::default())
            .unwrap();
        pack.write_all(br#"{"formatVersion":1,"game":"minecraft","versionId":"1","name":"Prueba","files":[],"dependencies":{"minecraft":"1.21.1"}}"#).unwrap();
        pack.start_file("overrides/mods/propio.jar", SimpleFileOptions::default())
            .unwrap();
        pack.write_all(b"ejemplo").unwrap();
        let bytes = pack.finish().unwrap().into_inner();
        crate::invites::enable(_dir.path(), &_dir.path().join("web")).unwrap();
        let protocol::ServerEvent::PackInvite { code, .. } =
            crate::invites::share(STANDARD.encode(&bytes), 1, 1).unwrap()
        else {
            panic!("Falta el código")
        };
        assert_eq!(code.len(), 30);
        let post = || {
            Request::post("/v1/invitaciones")
                .body(Body::from(code.clone()))
                .unwrap()
        };
        let response = app.clone().oneshot(post()).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        assert_eq!(
            axum::body::to_bytes(response.into_body(), bytes.len())
                .await
                .unwrap(),
            bytes
        );
        assert_eq!(
            app.clone().oneshot(post()).await.unwrap().status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            request(&app, Method::GET, &format!("/{code}"))
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn serves_files_with_cache_headers() {
        let (_dir, app) = setup();
        let res = request(&app, Method::GET, "/modpacks.json").await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[header::CACHE_CONTROL], CACHE_INDEX);

        let res = request(&app, Method::HEAD, "/pack/mods/a.jar").await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[header::CACHE_CONTROL], CACHE_ASSET);
    }

    #[tokio::test]
    async fn rejects_other_methods() {
        let (_dir, app) = setup();
        for method in [Method::POST, Method::PUT, Method::DELETE, Method::OPTIONS] {
            let res = request(&app, method, "/modpacks.json").await;
            assert_eq!(res.status(), StatusCode::METHOD_NOT_ALLOWED);
        }
    }

    #[tokio::test]
    async fn rejects_traversal_hidden_files_and_listings() {
        let (_dir, app) = setup();
        for uri in [
            "/../secreto.txt",
            "/pack/../../secreto.txt",
            "/pack/%2e%2e/%2e%2e/secreto.txt",
            "/.packwizignore",
            "/",
            "/pack/",
            "/pack",
            "/no-existe.json",
        ] {
            let res = request(&app, Method::GET, uri).await;
            assert_eq!(res.status(), StatusCode::NOT_FOUND, "{uri}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rejects_symlinks_outside_web_root() {
        let (_dir, app) = setup();
        let res = request(&app, Method::GET, "/fuera.txt").await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let res = request(&app, Method::GET, "/dentro.json").await;
        assert_eq!(res.status(), StatusCode::OK);
    }
}
