//! Cuenta de GitHub del Manager y repositorios del estudio.
use crate::core::github;
use serde_json::{json, Value};

const LOGIN_CODE: &str = "studio-login-code";
const MAX_JAR_BYTES: usize = 30 * 1024 * 1024;

fn component(value: &str) -> bool {
    (1..=100).contains(&value.len())
        && value.starts_with(|c: char| c.is_ascii_alphanumeric())
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}

/// Indica si hay una sesión de GitHub para consultar los mods del estudio.
#[tauri::command]
pub async fn studio_session() -> Result<bool, String> {
    Ok(github::account().await?.is_some())
}

/// Sesión de GitHub del Manager.
#[derive(serde::Serialize)]
pub struct Account {
    login: Option<String>,
    install_url: String,
}

#[tauri::command]
pub async fn github_account() -> Result<Account, String> {
    Ok(Account {
        login: github::account().await?,
        install_url: github::install_url(),
    })
}

#[tauri::command]
pub async fn github_logout() {
    github::logout().await;
}

#[tauri::command]
pub async fn github_repositories() -> Result<Vec<github::Writable>, String> {
    github::writable_repositories().await
}

/// Envía al agente el acceso vigente. El frontend solo lo pide para agentes que ya lo usan.
#[tauri::command]
pub async fn github_renew(
    state: tauri::State<'_, crate::core::state::AppState>,
) -> Result<(), String> {
    let token = github::session_token().await?;
    super::servers::send(&state, protocol::ClientRequest::RenewGithubToken { token })
        .await
        .map_err(|e| e.to_string())
}

/// Inicia sesión en GitHub. La clave se escribe solo en su web.
#[tauri::command]
pub async fn studio_login(app: tauri::AppHandle) -> Result<(), String> {
    use tauri::Emitter;
    github::login(|code| {
        if let Err(e) = app.emit(LOGIN_CODE, code) {
            eprintln!("[GitHub] no pude mostrar el código: {e}");
        }
    })
    .await
}

fn repository(repo: &Value) -> Value {
    json!({"name": repo["name"], "private": repo["private"]})
}

/// Los JAR de una release publicada.
fn jars(release: &Value) -> Vec<Value> {
    let assets = release["assets"].as_array().map_or(&[][..], Vec::as_slice);
    assets
        .iter()
        .filter(|_| release["draft"] == false)
        .filter(|a| a["name"].as_str().is_some_and(|n| n.ends_with(".jar")))
        .map(|a| {
            json!({"id": a["id"], "name": a["name"], "digest": a["digest"],
                "updated": a["updated_at"], "url": a["browser_download_url"],
                "tag": release["tag_name"]})
        })
        .collect()
}

#[tauri::command]
pub async fn studio_repositories(org: String) -> Result<Vec<Value>, String> {
    // `cuenta/repositorio` consulta solo ese repositorio.
    if let Some((owner, repo)) = org.split_once('/') {
        if !component(owner) || !component(repo) {
            return Err("Repositorio inválido.".into());
        }
        let found = github::get(&format!("repos/{owner}/{repo}")).await?;
        return Ok(vec![repository(&found)]);
    }
    if !component(&org) {
        return Err("Organización inválida.".into());
    }
    let found = github::list(&format!("orgs/{org}/repos")).await?;
    Ok(found.iter().map(repository).collect())
}

#[tauri::command]
pub async fn studio_assets(org: String, repo: String) -> Result<Vec<Value>, String> {
    if !component(&org) || !component(&repo) {
        return Err("Repositorio inválido.".into());
    }
    let releases = github::list(&format!("repos/{org}/{repo}/releases")).await?;
    Ok(releases.iter().flat_map(jars).collect())
}

async fn download(org: &str, repo: &str, asset: u64) -> Result<Vec<u8>, String> {
    let path = format!("repos/{org}/{repo}/releases/assets/{asset}");
    github::download(&path, MAX_JAR_BYTES).await
}

/// ¿El JAR declara el cargador y la versión de Minecraft del pack?
#[tauri::command]
pub async fn studio_asset_supported(
    org: String,
    repo: String,
    asset: u64,
    loader: String,
    minecraft: String,
) -> Result<bool, String> {
    if !component(&org) || !component(&repo) {
        return Err("Repositorio inválido.".into());
    }
    let data = download(&org, &repo, asset).await?;
    Ok(lumineria_common::modcompat::jar_supports(
        &data, &loader, &minecraft,
    ))
}

#[tauri::command]
pub async fn studio_import_asset(
    state: tauri::State<'_, crate::core::state::AppState>,
    org: String,
    repo: String,
    asset: u64,
    filename: String,
    id: String,
) -> Result<Vec<String>, String> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    if !component(&org)
        || !component(&repo)
        || filename.len() > 255
        || filename.starts_with(['.', '-'])
        || filename.contains(['/', '\\', ':'])
        || filename.contains("..")
        || filename.chars().any(char::is_control)
        || !filename.ends_with(".jar")
    {
        return Err("Archivo de release inválido.".into());
    }
    let data = download(&org, &repo, asset).await?;
    // El agente puede enlazar el JAR a Modrinth o CurseForge, que usan otros hashes.
    let hashes = hashes(&data);
    super::servers::upload_mod_packwiz(
        state,
        id,
        filename,
        STANDARD.encode(data),
        "mods".into(),
        protocol::FileScope::Packwiz,
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok(hashes)
}

fn hashes(data: &[u8]) -> Vec<String> {
    use sha2::Digest;
    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }
    vec![
        hex(&sha1::Sha1::digest(data)),
        hex(&sha2::Sha256::digest(data)),
        hex(&sha2::Sha512::digest(data)),
    ]
}

#[tauri::command]
pub async fn studio_build(org: String, repo: String, etiqueta: String) -> Result<(), String> {
    if !component(&org) || !component(&repo) {
        return Err("Repositorio de compilación inválido.".into());
    }
    if !etiqueta.is_empty() && (!component(&etiqueta) || etiqueta.len() > 80) {
        return Err("La etiqueta admite hasta 80 letras, números, puntos o guiones.".into());
    }
    let start = async {
        let info = github::get(&format!("repos/{org}/{repo}")).await?;
        let body = json!({"ref": info["default_branch"],
            "inputs": {"organizacion": org, "etiqueta": etiqueta}});
        let path = format!("repos/{org}/{repo}/actions/workflows/compilar-estudio.yml/dispatches");
        github::post(&path, &body).await
    };
    start.await.map_err(|e: String| format!("No se pudo iniciar el flujo. Comprobá que compilar-estudio.yml esté en la rama principal y que tu sesión tenga permiso de escritura en Actions. {e}"))
}

#[cfg(test)]
mod tests {
    use super::{component, hashes, jars};
    use serde_json::json;
    #[test]
    fn solo_lista_jar_de_releases_publicadas() {
        let release = |draft: bool| {
            json!({"draft": draft, "tag_name": "v1", "assets": [
                {"id": 1, "name": "a.jar", "digest": null, "updated_at": "x", "browser_download_url": "u"},
                {"id": 2, "name": "a.zip"}]})
        };
        assert_eq!(
            jars(&release(false)),
            [
                json!({"id": 1, "name": "a.jar", "digest": null, "updated": "x", "url": "u", "tag": "v1"})
            ]
        );
        assert!(jars(&release(true)).is_empty());
    }
    #[test]
    fn calcula_los_hashes_que_usa_packwiz() {
        let calculados = hashes(b"abc");
        assert_eq!(
            calculados.iter().map(String::len).collect::<Vec<_>>(),
            [40, 64, 128]
        );
        assert!(calculados[0].starts_with("a9993e36"));
    }
    #[test]
    fn valida_componentes_de_github() {
        assert!(component("leyenda-DamaTapada"));
        for bad in ["", "--help", "../a", "a/b", "x?token"] {
            assert!(!component(bad));
        }
    }
}
