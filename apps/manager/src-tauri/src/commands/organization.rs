//! El Manager usa la sesión local de gh para consultar repositorios del estudio.
use std::process::Stdio;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

fn component(value: &str) -> bool {
    (1..=100).contains(&value.len())
        && value.starts_with(|c: char| c.is_ascii_alphanumeric())
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}

async fn github(args: &[&str], limit: u64) -> Result<Vec<u8>, String> {
    let mut child = Command::new("gh")
        .args(args)
        .env("GH_HOST", "github.com")
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "Instalá GitHub CLI (gh) e iniciá sesión en el equipo del Manager.")?;
    let mut data = Vec::new();
    child
        .stdout
        .take()
        .ok_or("Falta la salida de gh.")?
        .take(limit + 1)
        .read_to_end(&mut data)
        .await
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > limit {
        return Err("La respuesta supera el límite de tamaño.".into());
    }
    if !child.wait().await.map_err(|e| e.to_string())?.success() {
        return Err("GitHub no pudo completar la consulta. Revisá tu sesión, permisos y si existe una release publicada.".into());
    }
    Ok(data)
}

async fn list(endpoint: &str, filter: &str) -> Result<Vec<serde_json::Value>, String> {
    let data = github(
        &["api", "--paginate", endpoint, "--jq", filter],
        4 * 1024 * 1024,
    )
    .await?;
    serde_json::Deserializer::from_slice(&data)
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// Indica si GitHub CLI tiene una sesión válida en este equipo.
#[tauri::command]
pub async fn studio_session() -> Result<bool, String> {
    let status = Command::new("gh")
        .args(["auth", "status", "--hostname", "github.com"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .status()
        .await
        .map_err(|_| "Instalá GitHub CLI (gh) en el equipo del Manager.")?;
    Ok(status.success())
}

/// Código de un solo uso que `gh` escribe para el acceso por navegador.
fn device_code(line: &str) -> Option<&str> {
    line.split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .find(|word| {
            word.len() == 9
                && word.bytes().enumerate().all(|(i, c)| {
                    if i == 4 {
                        c == b'-'
                    } else {
                        c.is_ascii_uppercase() || c.is_ascii_digit()
                    }
                })
        })
}

/// Inicia sesión con GitHub CLI. La clave se escribe solo en la web de GitHub y `gh` guarda la sesión.
#[tauri::command]
pub async fn studio_login(app: tauri::AppHandle) -> Result<(), String> {
    use tauri::Emitter;
    use tokio::io::AsyncBufReadExt;
    let mut child = Command::new("gh")
        .args(["auth", "login", "--hostname", "github.com"])
        .args(["--git-protocol", "https", "--skip-ssh-key", "--web"])
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "Instalá GitHub CLI (gh) en el equipo del Manager.")?;
    let stderr = child.stderr.take().ok_or("Falta la salida de gh.")?;
    let login = async {
        let mut lines = tokio::io::BufReader::new(stderr).lines();
        while let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? {
            if let Some(code) = device_code(&line) {
                app.emit("studio-login-code", code)
                    .map_err(|e| e.to_string())?;
            }
        }
        child.wait().await.map_err(|e| e.to_string())
    };
    let status = tokio::time::timeout(std::time::Duration::from_secs(15 * 60), login)
        .await
        .map_err(|_| "El código de GitHub venció. Volvé a intentarlo.")??;
    if !status.success() {
        return Err("GitHub no completó el inicio de sesión. Volvé a intentarlo.".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn studio_repositories(org: String) -> Result<Vec<serde_json::Value>, String> {
    // `cuenta/repositorio` consulta solo ese repositorio.
    if let Some((owner, repo)) = org.split_once('/') {
        if !component(owner) || !component(repo) {
            return Err("Repositorio inválido.".into());
        }
        let endpoint = format!("repos/{owner}/{repo}");
        return list(&endpoint, "{name, private} | @json").await;
    }
    if !component(&org) {
        return Err("Organización inválida.".into());
    }
    let endpoint = format!("orgs/{org}/repos?per_page=100");
    list(&endpoint, ".[] | {name, private} | @json").await
}

#[tauri::command]
pub async fn studio_assets(org: String, repo: String) -> Result<Vec<serde_json::Value>, String> {
    if !component(&org) || !component(&repo) {
        return Err("Repositorio inválido.".into());
    }
    let endpoint = format!("repos/{org}/{repo}/releases?per_page=100");
    list(&endpoint, r#".[] | select(.draft == false) | .tag_name as $tag | .assets[] | select(.name | endswith(".jar")) | {id,name,digest,updated:.updated_at,url:.browser_download_url,tag:$tag} | @json"#).await
}

async fn download(org: &str, repo: &str, asset: u64) -> Result<Vec<u8>, String> {
    let endpoint = format!("repos/{org}/{repo}/releases/assets/{asset}");
    github(
        &["api", "-H", "Accept: application/octet-stream", &endpoint],
        30 * 1024 * 1024,
    )
    .await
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
    let release = format!("etiqueta={etiqueta}");
    let repository = format!("{org}/{repo}");
    let source = format!("organizacion={org}");
    github(&["workflow", "run", "compilar-estudio.yml", "--repo", &repository, "-f", &source, "-f", &release], 64 * 1024)
        .await.map_err(|_| "No se pudo iniciar el flujo. Comprobá que compilar-estudio.yml esté en la rama principal y que tu sesión tenga permiso de escritura en Actions.".to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{component, device_code, hashes};
    #[test]
    fn encuentra_el_codigo_de_acceso() {
        let line = "! One-time code (AB12-CD34) copied to clipboard";
        assert_eq!(device_code(line), Some("AB12-CD34"));
        assert_eq!(device_code("https://github.com/login/device"), None);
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
