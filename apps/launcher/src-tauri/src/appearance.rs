use crate::auth::{microsoft::now_ts, session::list_accounts};
use reqwest::multipart::{Form, Part};
use serde::{Deserialize, Serialize};

const PROFILE: &str = "https://api.minecraftservices.com/minecraft/profile";
#[derive(Serialize, Deserialize)]
struct Texture {
    id: String,
    url: String,
    state: String,
    #[serde(default)]
    alias: String,
    #[serde(default)]
    variant: String,
}
#[derive(Serialize, Deserialize)]
pub struct Profile {
    skins: Vec<Texture>,
    capes: Vec<Texture>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Change {
    Read,
    Reset,
    Skin { variant: String, png: Vec<u8> },
    Cape { id: String },
}

fn check_skin(png: &[u8], variant: &str) -> Result<(), String> {
    if !matches!(variant, "classic" | "slim")
        || png.len() > 512 * 1024
        || png.get(16..20) != Some(&64u32.to_be_bytes())
        || ![32u32, 64]
            .iter()
            .any(|n| png.get(20..24) == Some(&n.to_be_bytes()))
        || image::load_from_memory_with_format(png, image::ImageFormat::Png).is_err()
    {
        return Err("Elegí una skin PNG de 64 × 64 o 64 × 32 válida.".into());
    }
    Ok(())
}

async fn request(
    builder: reqwest::RequestBuilder,
    token: &str,
) -> Result<reqwest::Response, String> {
    let response = builder
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| "No se pudo contactar con Minecraft.")?;
    match response.status().as_u16() {
        200..=299 => Ok(response),
        401 | 403 => Err("Minecraft rechazó la sesión. Volvé a iniciar sesión.".into()),
        429 => Err("Demasiados cambios. Esperá antes de volver a intentarlo.".into()),
        code => Err(format!("Minecraft no completó la operación (HTTP {code}).")),
    }
}

#[tauri::command]
pub async fn minecraft_appearance(
    app: tauri::AppHandle,
    account: String,
    change: Change,
) -> Result<Profile, String> {
    let store = list_accounts(app).map_err(|e| e.to_string())?;
    let session = store
        .active()
        .filter(|s| s.account_id() == account && s.user_type == "msa" && s.expires_at > now_ts())
        .ok_or("La sesión cambió o venció. Volvé a iniciar sesión.")?;
    apply_change(PROFILE, &session.access_token, change).await
}

async fn apply_change(endpoint: &str, token: &str, change: Change) -> Result<Profile, String> {
    let client = crate::net::http_client();
    let cape_url = format!("{endpoint}/capes/active");
    let update = match change {
        Change::Read => None,
        Change::Reset => Some(client.delete(format!("{endpoint}/skins/active"))),
        Change::Skin { variant, png } => {
            check_skin(&png, &variant)?;
            let part = Part::bytes(png)
                .file_name("skin.png")
                .mime_str("image/png")
                .map_err(|e| e.to_string())?;
            Some(
                client
                    .post(format!("{endpoint}/skins"))
                    .multipart(Form::new().text("variant", variant).part("file", part)),
            )
        }
        Change::Cape { id } if id.is_empty() => Some(client.delete(cape_url)),
        Change::Cape { id }
            if id.len() <= 64 && id.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-') =>
        {
            Some(client.put(cape_url).json(&serde_json::json!({"capeId":id})))
        }
        _ => return Err("Capa inválida.".into()),
    };
    if let Some(builder) = update {
        request(builder, token).await?;
    }
    let profile: Profile = request(client.get(endpoint), token)
        .await?
        .json()
        .await
        .map_err(|_| "Minecraft devolvió un perfil inválido.")?;
    Ok(profile)
}
#[tauri::command]
pub fn ely_skins() -> Result<(), String> {
    open::that("https://ely.by/skins").map_err(|e| e.to_string())
}

#[test]
fn valida_png_y_modelo() {
    use std::io::Cursor;
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(64, 64)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    assert!(check_skin(png.get_ref(), "slim").is_ok());
    assert!(check_skin(png.get_ref(), "otro").is_err());
    assert!(check_skin(&png.get_ref()[..24], "classic").is_err());
    assert!(check_skin(&[], "classic").is_err());
}

#[tauri::command]
pub async fn texture_png(url: String) -> Result<Vec<u8>, String> {
    let hash = url
        .strip_prefix("https://textures.minecraft.net/texture/")
        .or_else(|| url.strip_prefix("http://textures.minecraft.net/texture/"))
        .filter(|s| (40..=64).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or("Textura inválida.")?;
    download_texture(format!("https://textures.minecraft.net/texture/{hash}")).await
}

#[tauri::command]
pub async fn ely_texture(name: String) -> Result<Vec<u8>, String> {
    if !crate::auth::offline::is_valid_minecraft_username(&name) {
        return Err("Nombre de Minecraft inválido.".into());
    }
    download_texture(format!("https://skinsystem.ely.by/skins/{name}.png")).await
}

async fn download_texture(url: String) -> Result<Vec<u8>, String> {
    let mut response = crate::net::http_client()
        .get(url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|_| "No se encontró la textura o no se pudo descargar.")?;
    let mut png = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "Textura incompleta.")? {
        if png.len() + chunk.len() > 512 * 1024 {
            return Err("Textura demasiado grande.".into());
        }
        png.extend_from_slice(&chunk);
    }
    check_skin(&png, "classic")?;
    Ok(png)
}

#[tokio::test]
async fn aplicar_capa_relee_perfil_y_rechaza_sesion_vencida() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", server.local_addr().unwrap());
    let service = tokio::spawn(async move {
        for (request, status, body) in [
            ("PUT /capes/active", "204 No Content", ""),
            ("GET / ", "200 OK", r#"{"skins":[],"capes":[]}"#),
            ("DELETE /skins/active", "401 Unauthorized", ""),
        ] {
            let (mut socket, _) = server.accept().await.unwrap();
            let mut input = [0; 4096];
            let size = socket.read(&mut input).await.unwrap();
            assert!(input[..size].starts_with(request.as_bytes()));
            socket.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
        }
    });
    let result = apply_change(&endpoint, "prueba", Change::Cape { id: "abcd".into() })
        .await
        .unwrap();
    assert!(result.capes.is_empty());
    assert!(apply_change(&endpoint, "prueba", Change::Reset)
        .await
        .err()
        .unwrap()
        .contains("sesión"));
    service.await.unwrap();
}
