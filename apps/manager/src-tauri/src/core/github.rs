//! Sesión de GitHub del Manager y llamadas a su API.
//!
//! Se entra con la GitHub App de Lumineria y un código de dispositivo: la clave solo se
//! escribe en la web de GitHub. La App solo ve los repositorios que cada organización le
//! dio. La sesión vive en el llavero del sistema y se renueva sola.

use super::last_connection::{SystemKeyring, TokenStore};
use reqwest::{header, Method, RequestBuilder, Response, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex;

/// Client ID de la GitHub App. Es público: no permite nada sin que una persona autorice.
const CLIENT_ID: &str = "Iv23liEWc5ogaO3Vbj1G";
/// Nombre de la App en `github.com/apps/<nombre>`.
const APP_SLUG: &str = "lumineria-manager";

const API: &str = "https://api.github.com";
const LOGIN: &str = "https://github.com/login";
const ACCOUNT: &str = "github";
const PER_PAGE: usize = 100;
const MAX_PAGES: usize = 20;
/// Se renueva con este margen, así el acceso enviado al agente nunca llega vencido.
const MARGIN_SECS: u64 = 60 * 60;

#[derive(Clone, Serialize, Deserialize)]
struct Session {
    login: String,
    token: String,
    refresh: Option<String>,
    expires_at: Option<u64>,
}

/// Copia en memoria. El cerrojo evita dos renovaciones a la vez: cada una invalida la anterior.
static SESSION: Mutex<Option<Session>> = Mutex::const_new(None);

/// Página donde se da permiso a la App sobre una organización o cuenta.
pub fn install_url() -> String {
    format!("https://github.com/apps/{APP_SLUG}/installations/new")
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent("LumineriaManager/2.0")
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| e.to_string())
}

fn offline(_: reqwest::Error) -> String {
    "No se pudo conectar con GitHub. Revisá tu conexión.".into()
}

// ---------- Llavero ----------

async fn stored() -> Option<Session> {
    let text = tauri::async_runtime::spawn_blocking(|| SystemKeyring.get(ACCOUNT))
        .await
        .ok()?
        .ok()??;
    serde_json::from_str(&text).ok()
}

/// Sin llavero la sesión dura hasta cerrar el Manager.
async fn store(session: &Session) {
    let Ok(text) = serde_json::to_string(session) else {
        return;
    };
    let saved =
        tauri::async_runtime::spawn_blocking(move || SystemKeyring.set(ACCOUNT, &text)).await;
    if !matches!(saved, Ok(Ok(()))) {
        eprintln!("[GitHub] sin llavero del sistema: la sesión dura hasta cerrar el Manager");
    }
}

async fn erase() {
    let _ = tauri::async_runtime::spawn_blocking(|| SystemKeyring.delete(ACCOUNT)).await;
}

// ---------- Sesión ----------

/// Respuesta de `login/oauth/access_token`: acceso concedido o motivo del rechazo.
#[derive(Deserialize)]
struct Grant {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
    error: Option<String>,
}

impl Grant {
    fn session(self, login: String, now: u64) -> Option<Session> {
        Some(Session {
            login,
            token: self.access_token?,
            refresh: self.refresh_token,
            expires_at: self.expires_in.map(|secs| now + secs),
        })
    }
}

async fn grant(form: &[(&str, &str)]) -> Result<Grant, String> {
    client()?
        .post(format!("{LOGIN}/oauth/access_token"))
        .header(header::ACCEPT, "application/json")
        .form(form)
        .send()
        .await
        .map_err(offline)?
        .json()
        .await
        .map_err(|_| "GitHub respondió algo inesperado.".to_string())
}

fn needs_renewal(session: &Session, now: u64) -> bool {
    session.expires_at.is_some_and(|at| at <= now + MARGIN_SECS)
}

/// Sesión vigente, renovada si le queda poco. `None` si nadie inició sesión.
async fn session() -> Result<Option<Session>, String> {
    let mut current = SESSION.lock().await;
    if current.is_none() {
        *current = stored().await;
    }
    let Some(old) = current.clone() else {
        return Ok(None);
    };
    if !needs_renewal(&old, now()) {
        return Ok(Some(old));
    }
    let renewed = match &old.refresh {
        Some(refresh) => {
            grant(&[
                ("client_id", CLIENT_ID),
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh),
            ])
            .await
        }
        None => Err("La sesión de GitHub venció.".into()),
    };
    match renewed {
        Ok(answer) if answer.access_token.is_some() => {
            let session = answer.session(old.login, now());
            if let Some(session) = &session {
                store(session).await;
            }
            current.clone_from(&session);
            Ok(session)
        }
        // GitHub ya no acepta la renovación: hay que volver a entrar.
        Ok(answer) if answer.error.as_deref() == Some("bad_refresh_token") => {
            *current = None;
            erase().await;
            Ok(None)
        }
        // Un fallo pasajero no estorba mientras el acceso siga vigente.
        _ if old.expires_at.is_some_and(|at| at > now()) => Ok(Some(old)),
        Ok(answer) => Err(format!(
            "GitHub no renovó la sesión ({}).",
            answer.error.unwrap_or_default()
        )),
        Err(e) => Err(e),
    }
}

/// Usuario conectado.
pub async fn account() -> Result<Option<String>, String> {
    Ok(session().await?.map(|s| s.login))
}

pub async fn session_token() -> Result<String, String> {
    let session = session().await?;
    Ok(session.ok_or("Conectá tu cuenta de GitHub.")?.token)
}

pub async fn logout() {
    *SESSION.lock().await = None;
    erase().await;
}

#[derive(Deserialize)]
struct Device {
    device_code: Option<String>,
    user_code: Option<String>,
    interval: Option<u64>,
    expires_in: Option<u64>,
    error: Option<String>,
}

fn login_error(code: &str) -> String {
    match code {
        "expired_token" => "El código de GitHub venció. Volvé a intentarlo.".into(),
        "access_denied" => "Cancelaste el acceso en GitHub.".into(),
        "device_flow_disabled" => {
            "La App de GitHub no tiene activado «Device Flow» en sus ajustes.".into()
        }
        "incorrect_client_credentials" | "Not Found" => {
            "El Client ID de la App de GitHub no es válido.".into()
        }
        other => format!("GitHub no completó el inicio de sesión ({other})."),
    }
}

/// Inicia sesión. `show` recibe el código que hay que escribir en GitHub.
pub async fn login(show: impl FnOnce(&str)) -> Result<(), String> {
    let device: Device = client()?
        .post(format!("{LOGIN}/device/code"))
        .header(header::ACCEPT, "application/json")
        .form(&[("client_id", CLIENT_ID)])
        .send()
        .await
        .map_err(offline)?
        .json()
        .await
        .map_err(|_| "GitHub respondió algo inesperado.")?;
    let (Some(device_code), Some(user_code)) = (device.device_code, device.user_code) else {
        return Err(login_error(&device.error.unwrap_or_default()));
    };
    show(&user_code);

    let mut wait = device.interval.unwrap_or(5).max(1);
    let deadline = now() + device.expires_in.unwrap_or(900);
    let answer = loop {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        if now() >= deadline {
            return Err(login_error("expired_token"));
        }
        // Un corte de red mientras se espera no pierde el código.
        let Ok(answer) = grant(&[
            ("client_id", CLIENT_ID),
            ("device_code", &device_code),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ])
        .await
        else {
            continue;
        };
        match answer.error.as_deref() {
            None => break answer,
            Some("authorization_pending") => {}
            Some("slow_down") => wait += 5,
            Some(code) => return Err(login_error(code)),
        }
    };
    let token = answer.access_token.clone().unwrap_or_default();
    let user = json(request(&token, Method::GET, "user")?).await?;
    let name = user["login"].as_str().unwrap_or_default().to_string();
    let session = answer
        .session(name, now())
        .ok_or("GitHub no entregó el acceso.")?;
    let mut current = SESSION.lock().await;
    store(&session).await;
    *current = Some(session);
    Ok(())
}

// ---------- API ----------

fn request(token: &str, method: Method, path: &str) -> Result<RequestBuilder, String> {
    Ok(client()?
        .request(method, format!("{API}/{path}"))
        .bearer_auth(token)
        .header(header::ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28"))
}

async fn send(request: RequestBuilder) -> Result<Response, String> {
    let response = request.send().await.map_err(offline)?;
    match response.status() {
        status if status.is_success() => Ok(response),
        StatusCode::UNAUTHORIZED => {
            Err("GitHub ya no acepta la sesión. Volvé a conectar tu cuenta.".into())
        }
        StatusCode::FORBIDDEN | StatusCode::NOT_FOUND => {
            Err("No existe o tu cuenta no tiene permiso en GitHub.".into())
        }
        status => Err(format!("GitHub no completó la consulta ({status}).")),
    }
}

async fn json(request: RequestBuilder) -> Result<Value, String> {
    let response = send(request).await?;
    response
        .json()
        .await
        .map_err(|_| "GitHub respondió algo inesperado.".into())
}

pub async fn get(path: &str) -> Result<Value, String> {
    json(request(&session_token().await?, Method::GET, path)?).await
}

async fn pages(token: &str, path: &str, key: Option<&str>) -> Result<Vec<Value>, String> {
    let mut all = Vec::new();
    for page in 1..=MAX_PAGES {
        let url = format!("{path}?per_page={PER_PAGE}&page={page}");
        let mut body = json(request(token, Method::GET, &url)?).await?;
        let items = match key {
            Some(key) => body[key].take(),
            None => body,
        };
        let Value::Array(items) = items else {
            return Err("GitHub respondió algo inesperado.".into());
        };
        let last = items.len() < PER_PAGE;
        all.extend(items);
        if last {
            break;
        }
    }
    Ok(all)
}

/// Todas las páginas de una lista.
pub async fn list(path: &str) -> Result<Vec<Value>, String> {
    pages(&session_token().await?, path, None).await
}

pub async fn post(path: &str, body: &Value) -> Result<(), String> {
    let request = request(&session_token().await?, Method::POST, path)?.json(body);
    send(request).await.map(drop)
}

pub async fn download(path: &str, limit: usize) -> Result<Vec<u8>, String> {
    let request = client()?
        .get(format!("{API}/{path}"))
        .bearer_auth(session_token().await?)
        .header(header::ACCEPT, "application/octet-stream");
    let mut response = send(request).await?;
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(offline)? {
        if data.len() + chunk.len() > limit {
            return Err("La respuesta supera el límite de tamaño.".into());
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

/// Repositorio donde la cuenta puede publicar.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Writable {
    name: String,
    /// Ya sirve una web: es el candidato natural para el catálogo.
    pages: bool,
}

fn writable(repo: &Value) -> Option<Writable> {
    let usable = repo["permissions"]["push"] == true && repo["archived"] != true;
    usable.then_some(Writable {
        name: repo["full_name"].as_str()?.to_string(),
        pages: repo["has_pages"] == true,
    })
}

/// Repositorios que las organizaciones dieron a la App y donde la cuenta puede escribir.
pub async fn writable_repositories() -> Result<Vec<Writable>, String> {
    let token = session_token().await?;
    let mut found = Vec::new();
    for installation in pages(&token, "user/installations", Some("installations")).await? {
        let Some(id) = installation["id"].as_u64() else {
            continue;
        };
        let path = format!("user/installations/{id}/repositories");
        let repos = pages(&token, &path, Some("repositories")).await?;
        found.extend(repos.iter().filter_map(writable));
    }
    found.sort_by(|a, b| (!a.pages, &a.name).cmp(&(!b.pages, &b.name)));
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn grant(value: Value) -> Grant {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn la_sesion_se_renueva_antes_de_vencer() {
        let answer = grant(json!({"access_token": "ghu_a", "refresh_token": "ghr_b",
            "expires_in": 28800, "token_type": "bearer"}));
        let session = answer.session("ana".into(), 1000).unwrap();
        assert_eq!(session.expires_at, Some(29800));
        assert!(!needs_renewal(&session, 1000));
        assert!(needs_renewal(&session, 29800 - MARGIN_SECS));
    }

    #[test]
    fn un_acceso_sin_vencimiento_no_se_renueva() {
        let session = grant(json!({"access_token": "ghu_a"}))
            .session("ana".into(), 0)
            .unwrap();
        assert!(!needs_renewal(&session, u64::MAX - MARGIN_SECS));
    }

    #[test]
    fn un_rechazo_no_crea_sesion() {
        let answer = grant(json!({"error": "authorization_pending"}));
        assert_eq!(answer.error.as_deref(), Some("authorization_pending"));
        assert!(answer.session("ana".into(), 0).is_none());
    }

    #[test]
    fn solo_ofrece_repositorios_donde_se_puede_publicar() {
        let repo = |push: bool, archived: bool| {
            json!({"full_name": "org/web", "has_pages": true, "archived": archived,
                "permissions": {"push": push}})
        };
        assert_eq!(
            writable(&repo(true, false)),
            Some(Writable {
                name: "org/web".into(),
                pages: true
            })
        );
        assert_eq!(writable(&repo(false, false)), None);
        assert_eq!(writable(&repo(true, true)), None);
    }
}
