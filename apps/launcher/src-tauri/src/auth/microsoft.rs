use serde_json::json;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{Manager, State};

use crate::auth::models::{AuthSession, DeviceCodeInfo};
use crate::net;
use crate::AppState;

fn client_id() -> &'static str {
    option_env!("LUMINERIA_MICROSOFT_CLIENT_ID")
        .filter(|id| !id.is_empty())
        .unwrap_or("00000000402b5328")
}
const SCOPE: &str = "XboxLive.signin offline_access";

pub(crate) const FLOW_DEVICE_CODE: &str = "device_code";
pub(crate) const FLOW_LEGACY: &str = "legacy";
const DEVICE_CODE_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode";
const TOKEN_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/token";

pub(crate) fn now_ts() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn request_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut bytes = md5::compute(format!("lumineria-{}", nanos)).0;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = hex::encode(bytes);
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

pub(crate) fn connection_error(service: &str, error: reqwest::Error) -> String {
    if error.is_timeout() {
        format!("{service} tardó demasiado en responder. Volvé a intentarlo.")
    } else {
        format!("No se pudo conectar con {service}. Revisá tu conexión y reintentá.")
    }
}

pub(crate) async fn read_json(
    resp: reqwest::Response,
    who: &str,
) -> Result<(reqwest::StatusCode, serde_json::Value), String> {
    let status = resp.status();
    let body = resp.text().await.map_err(|e| connection_error(who, e))?;
    parse_response(status, &body, who)
}

fn parse_response(
    status: reqwest::StatusCode,
    body: &str,
    who: &str,
) -> Result<(reqwest::StatusCode, serde_json::Value), String> {
    if status.as_u16() == 429 || status.is_server_error() {
        if status.is_server_error() && who.starts_with("Microsoft") {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(body) {
                let code = json["error"].as_str().unwrap_or_default();
                if matches!(
                    code,
                    "invalid_grant"
                        | "invalid_client"
                        | "unauthorized_client"
                        | "invalid_request"
                        | "invalid_scope"
                        | "server_error"
                        | "temporarily_unavailable"
                ) {
                    return Err(format!(
                        "{who} (HTTP {}) — {code}. {}",
                        status.as_u16(),
                        oauth_error(&json).unwrap_or_default()
                    ));
                }
            }
        }
        check_status(status, who)?;
    }
    if body.trim().is_empty() {
        return Ok((status, serde_json::Value::Null));
    }
    let value = serde_json::from_str(body)
        .map_err(|_| format!("Respuesta inválida de {} (HTTP {})", who, status.as_u16()))?;
    Ok((status, value))
}

pub(crate) fn oauth_error(body: &serde_json::Value) -> Option<String> {
    let err = body["error"].as_str()?;
    let desc = body["error_description"].as_str().unwrap_or(err);
    if matches!(err, "invalid_client" | "unauthorized_client") || desc.contains("AADSTS700016") {
        return Some("Microsoft no reconoce el client_id de esta instalación.".into());
    }
    Some(
        match err {
            "invalid_grant" | "interaction_required" => "La sesión venció. Iniciá sesión de nuevo.",
            "authorization_declined" | "access_denied" => "Rechazaste el acceso en Microsoft.",
            "expired_token" => "El código venció. Pedí otro para continuar.",
            "temporarily_unavailable" => "Microsoft no está disponible. Reintentá más tarde.",
            _ => "Microsoft no pudo completar el acceso. Volvé a intentarlo.",
        }
        .into(),
    )
}

fn required<'a>(value: &'a serde_json::Value, service: &str) -> Result<&'a str, String> {
    value
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{service} devolvió una respuesta incompleta. Volvé a intentarlo."))
}

fn check_status(status: reqwest::StatusCode, service: &str) -> Result<(), String> {
    if status.is_success() {
        return Ok(());
    }
    let message = match status.as_u16() {
        429 => "demasiados intentos. Esperá unos minutos.",
        401 | 403 => {
            "el servicio rechazó el acceso. Revisá la cuenta y los permisos de la aplicación."
        }
        500..=599 => "servicio temporalmente no disponible. Reintentá más tarde.",
        _ => "no se pudo completar el acceso.",
    };
    Err(format!("{service} (HTTP {}) — {message}", status.as_u16()))
}

fn xsts_error(body: &serde_json::Value) -> String {
    match body["XErr"].as_i64().unwrap_or(0) {
        2148916233 => "Esta cuenta no tiene un perfil de Xbox Live.".into(),
        2148916238 => "Esta cuenta de menor necesita ser vinculada a una familia.".into(),
        _ => "XSTS rechazó la cuenta.".into(),
    }
}

#[tauri::command]
pub async fn ms_login_start(state: State<'_, AppState>) -> Result<DeviceCodeInfo, String> {
    let generation = state.ms_login_generation.fetch_add(1, Ordering::SeqCst) + 1;
    let resp = net::http_client()
        .post(DEVICE_CODE_URL)
        .form(&[("client_id", client_id()), ("scope", SCOPE)])
        .send()
        .await
        .map_err(|e| connection_error("Microsoft", e))?;
    let (status, body) = read_json(resp, "Microsoft").await?;
    if let Some(err) = oauth_error(&body) {
        return Err(err);
    }

    check_status(status, "Microsoft")?;
    Ok(DeviceCodeInfo {
        generation,
        device_code: body["device_code"]
            .as_str()
            .ok_or("Falta device_code")?
            .to_string(),
        user_code: body["user_code"]
            .as_str()
            .ok_or("Falta user_code")?
            .to_string(),
        verification_uri: body["verification_uri"]
            .as_str()
            .ok_or("Falta verification_uri")?
            .to_string(),
        interval: body["interval"].as_u64().unwrap_or(5),
        expires_in: body["expires_in"].as_u64().unwrap_or(900),
    })
}

#[tauri::command]
pub fn cancel_ms_login(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.ms_login_generation.fetch_add(1, Ordering::SeqCst);
    if let Some(window) = app.get_webview_window("ms-legacy-login") {
        window.close().map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn poll_response(
    status: reqwest::StatusCode,
    text: &str,
    retries: &mut u32,
    current_interval: &mut u64,
) -> Result<Option<serde_json::Value>, String> {
    let temporary = matches!(status.as_u16(), 500 | 502 | 503 | 504);
    let body = if temporary {
        serde_json::from_str(text).unwrap_or(serde_json::Value::Null)
    } else {
        parse_response(status, text, "Microsoft al confirmar el acceso")?.1
    };
    let error = body["error"].as_str();
    if temporary
        && matches!(
            error,
            None | Some("temporarily_unavailable" | "server_error")
        )
    {
        if *retries >= 3 {
            return Err(format!("Microsoft (HTTP {}) no pudo confirmar el acceso tras tres reintentos. Intentá iniciar sesión otra vez.",status.as_u16()));
        }
        *retries += 1;
        *current_interval += 5 * u64::from(*retries);
        return Ok(None);
    }
    match body["error"].as_str() {
        Some("authorization_pending") => return Ok(None),
        Some("slow_down") => {
            *current_interval += 5;
            return Ok(None);
        }
        Some(_) => return Err(oauth_error(&body).unwrap_or("Error desconocido".into())),
        None => {}
    }
    check_status(status, "Microsoft")?;
    Ok(Some(body))
}

#[tauri::command]
pub async fn ms_login_poll(
    app: tauri::AppHandle,
    generation: u64,
    device_code: String,
    interval: u64,
    expires_in: u64,
    state: State<'_, AppState>,
) -> Result<AuthSession, String> {
    if device_code.is_empty()
        || device_code.len() > 16384
        || !(1..=1800).contains(&expires_in)
        || interval > 60
    {
        return Err("Parámetros de autorización de Microsoft no válidos.".into());
    }
    let check_attempt = || {
        if generation != state.ms_login_generation.load(Ordering::SeqCst) {
            return Err("Inicio de sesión cancelado".to_owned());
        }
        Ok(())
    };
    let progress = |message: &str| {
        if tauri::Emitter::emit(&app, "ms-login-progress", (generation, message)).is_err() {
            eprintln!("No se pudo mostrar el progreso del acceso con Microsoft.");
        }
    };
    let start = std::time::Instant::now();
    let mut current_interval = interval.max(1);

    let mut retries = 0;
    let (ms_access_token, refresh_token) = loop {
        check_attempt()?;
        let lifetime = Duration::from_secs(expires_in);
        let remaining = lifetime.saturating_sub(start.elapsed());
        tokio::time::sleep(Duration::from_secs(current_interval).min(remaining)).await;
        check_attempt()?;
        if start.elapsed() >= lifetime {
            return Err("El código venció. Pedí otro para continuar.".into());
        }
        let resp = net::http_client()
            .post(TOKEN_URL)
            .form(&[
                ("client_id", client_id()),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("device_code", &device_code),
            ])
            .send()
            .await
            .map_err(|e| connection_error("Microsoft", e))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| connection_error("Microsoft", e))?;
        check_attempt()?;
        let previous = retries;
        let Some(body) = poll_response(status, &text, &mut retries, &mut current_interval)? else {
            if previous != retries {
                progress(&format!("Microsoft respondió HTTP {}. Reintento {retries} de 3 en {current_interval} s. Si ya autorizaste, no repitas el paso.",status.as_u16()));
            } else if previous > 0 {
                progress("Esperando que Microsoft confirme el acceso…");
            }
            continue;
        };
        break (
            required(&body["access_token"], "Microsoft")?.to_string(),
            body["refresh_token"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        );
    };
    check_attempt()?;
    progress("Microsoft confirmó el acceso. Verificando Xbox y Minecraft…");
    if let Some(main) = app.get_webview_window("main") {
        if main.unminimize().and_then(|_| main.set_focus()).is_err() {
            eprintln!("No se pudo enfocar la ventana tras autorizar Microsoft.");
        }
    }
    let result = minecraft_session(
        &format!("d={}", ms_access_token),
        refresh_token,
        FLOW_DEVICE_CODE,
    )
    .await;
    check_attempt()?;
    result
}

#[tauri::command]
pub async fn ms_refresh_session(
    refresh_token: String,
    auth_flow: Option<String>,
) -> Result<AuthSession, String> {
    if refresh_token.is_empty() {
        return Err("Iniciá sesión de nuevo.".into());
    }
    if auth_flow.as_deref() == Some(FLOW_LEGACY) {
        return super::microsoft_legacy::refresh_legacy(refresh_token).await;
    }

    let resp = net::http_client()
        .post(TOKEN_URL)
        .form(&[
            ("client_id", client_id()),
            ("grant_type", "refresh_token"),
            ("refresh_token", &refresh_token),
            ("scope", SCOPE),
        ])
        .send()
        .await
        .map_err(|e| connection_error("Microsoft", e))?;
    let (status, body) = read_json(resp, "Microsoft").await?;
    if let Some(err) = oauth_error(&body) {
        return Err(err);
    }

    check_status(status, "Microsoft")?;
    let ms_access_token = required(&body["access_token"], "Microsoft")?;
    let nuevo_refresh = body["refresh_token"]
        .as_str()
        .unwrap_or(&refresh_token)
        .to_string();
    minecraft_session(
        &format!("d={}", ms_access_token),
        nuevo_refresh,
        FLOW_DEVICE_CODE,
    )
    .await
}

pub(crate) async fn minecraft_session(
    rps_ticket: &str,
    refresh_token: String,
    auth_flow: &str,
) -> Result<AuthSession, String> {
    let resp = net::http_client().post("https://user.auth.xboxlive.com/user/authenticate").json(&json!({"Properties": {"AuthMethod": "RPS", "SiteName": "user.auth.xboxlive.com", "RpsTicket": rps_ticket}, "RelyingParty": "http://auth.xboxlive.com", "TokenType": "JWT"})).send().await.map_err(|e| connection_error("Xbox", e))?;
    let (status, xbl) = read_json(resp, "Xbox").await?;
    if !status.is_success() {
        return Err("Xbox Live rechazó la sesión.".into());
    }
    let xbl_token = required(&xbl["Token"], "Xbox")?;
    let uhs = required(&xbl["DisplayClaims"]["xui"][0]["uhs"], "Xbox")?;

    let resp = net::http_client().post("https://xsts.auth.xboxlive.com/xsts/authorize").json(&json!({"Properties": { "SandboxId": "RETAIL", "UserTokens": [xbl_token] }, "RelyingParty": "rp://api.minecraftservices.com/", "TokenType": "JWT"})).send().await.map_err(|e| connection_error("Xbox", e))?;
    let (status, xsts) = read_json(resp, "XSTS").await?;
    if !status.is_success() || xsts.get("XErr").is_some() {
        return Err(xsts_error(&xsts));
    }
    let xsts_token = required(&xsts["Token"], "Xbox")?;

    let resp = net::http_client()
        .post("https://api.minecraftservices.com/authentication/login_with_xbox")
        .json(&json!({ "identityToken": format!("XBL3.0 x={};{}", uhs, xsts_token) }))
        .send()
        .await
        .map_err(|e| connection_error("Minecraft", e))?;
    let (status, mc) = read_json(resp, "Minecraft").await?;
    check_status(status, "Minecraft")?;
    let mc_access_token = required(&mc["access_token"], "Minecraft")?.to_string();
    let expires_in = mc["expires_in"].as_i64().unwrap_or(86_400);

    let owns_minecraft = fetch_owns_minecraft(&mc_access_token).await;
    let resp = net::http_client()
        .get("https://api.minecraftservices.com/minecraft/profile")
        .bearer_auth(&mc_access_token)
        .send()
        .await
        .map_err(|e| connection_error("Minecraft", e))?;
    let (status, profile) = read_json(resp, "MC Profile").await?;

    if status.as_u16() == 404 {
        return Err(if owns_minecraft {
            "Cuenta premium sin perfil. Entrá a minecraft.net para crear tu nombre.".into()
        } else {
            "Esta cuenta no tiene comprado Minecraft.".into()
        });
    }

    check_status(status, "Perfil de Minecraft")?;
    Ok(AuthSession {
        username: required(&profile["name"], "Minecraft")?.to_string(),
        uuid: required(&profile["id"], "Minecraft")?.to_string(),
        access_token: mc_access_token,
        user_type: "msa".to_string(),
        refresh_token,
        expires_at: now_ts().saturating_add(expires_in),
        owns_minecraft,
        auth_flow: auth_flow.to_string(),
    })
}

async fn fetch_owns_minecraft(mc_access_token: &str) -> bool {
    let url = format!(
        "https://api.minecraftservices.com/entitlements/license?requestId={}",
        request_id()
    );
    if let Ok(resp) = net::http_client()
        .get(&url)
        .bearer_auth(mc_access_token)
        .send()
        .await
    {
        if let Ok(body) = resp.json::<serde_json::Value>().await {
            return body["items"]
                .as_array()
                .map(|items| {
                    items.iter().any(|item| {
                        matches!(
                            item["name"].as_str(),
                            Some("product_minecraft") | Some("game_minecraft")
                        )
                    })
                })
                .unwrap_or(false);
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn error_de_red_no_muestra_la_url() {
        let err = reqwest::Client::new()
            .get("ruta-invalida")
            .build()
            .unwrap_err();
        assert_eq!(
            connection_error("Microsoft", err),
            "No se pudo conectar con Microsoft. Revisá tu conexión y reintentá."
        );
    }

    #[test]
    fn no_expone_el_detalle_privado_del_proveedor() {
        let error =
            oauth_error(&json!({"error":"invalid_grant","error_description":"privado"})).unwrap();
        assert!(!error.contains("privado"));
        assert!(error.contains("sesión"));
    }

    #[test]
    fn errores_de_minecraft_no_se_confunden_con_un_perfil_valido() {
        assert!(check_status(reqwest::StatusCode::FORBIDDEN, "Minecraft")
            .unwrap_err()
            .contains("403"));
        assert!(check_status(reqwest::StatusCode::TOO_MANY_REQUESTS, "Xbox")
            .unwrap_err()
            .contains("Esperá"));
        assert!(required(&json!(null), "Minecraft").is_err());
        assert!(required(&json!(""), "Xbox").is_err());
    }

    #[test]
    fn identifica_el_rechazo_del_cliente() {
        assert!(oauth_error(&json!({"error":"invalid_client"}))
            .unwrap()
            .contains("client_id"));
    }

    #[test]
    fn recupera_aprobacion_tras_error_500() {
        use reqwest::StatusCode as S;
        let (mut retries, mut interval) = (0, 5);
        for (status, text) in [
            (S::BAD_REQUEST, r#"{"error":"authorization_pending"}"#),
            (S::INTERNAL_SERVER_ERROR, "<html>error</html>"),
        ] {
            assert!(poll_response(status, text, &mut retries, &mut interval)
                .unwrap()
                .is_none());
        }
        assert!(interval > 5);
        assert!(poll_response(
            S::OK,
            r#"{"access_token":"simulado"}"#,
            &mut retries,
            &mut interval
        )
        .unwrap()
        .is_some());
    }

    #[test]
    fn limita_reintentos_y_respeta_rechazo_y_vencimiento() {
        use reqwest::StatusCode as S;
        let (mut retries, mut interval) = (0, 5);
        for error in ["access_denied", "expired_token", "invalid_client"] {
            assert!(poll_response(
                S::INTERNAL_SERVER_ERROR,
                &json!({"error":error}).to_string(),
                &mut retries,
                &mut interval
            )
            .is_err());
        }
        assert_eq!(retries, 0);
        for expected in [10, 20, 35] {
            assert!(
                poll_response(S::SERVICE_UNAVAILABLE, "", &mut retries, &mut interval)
                    .unwrap()
                    .is_none()
            );
            assert_eq!(interval, expected);
        }
        let message = poll_response(
            S::INTERNAL_SERVER_ERROR,
            "privado",
            &mut retries,
            &mut interval,
        )
        .unwrap_err();
        assert!(message.contains("500") && !message.contains("privado"));
    }

    #[test]
    fn legacy_exchange_error() {
        let status = reqwest::StatusCode::INTERNAL_SERVER_ERROR;
        let service = "Microsoft al canjear el código";
        let message = parse_response(
            status,
            r#"{"error":"invalid_grant","error_description":"privado"}"#,
            service,
        )
        .unwrap_err();
        assert!(message.contains("invalid_grant"));
        assert!(!message.contains("privado"));
        for body in ["<html>privado</html>", r#"{"error":"privado"}"#] {
            let message = parse_response(status, body, service).unwrap_err();
            assert!(message.contains(service) && message.contains("500"));
            assert!(!message.contains("privado"));
        }
    }
}
