//! Editor de "Mi estudio": guarda `studio.json` y el logo, y los publica.

use super::super::state::AppState;
use lumineria_common::studio::Studio;
use protocol::{PackwizImage, ServerEvent};
use std::path::Path;
use tokio::sync::mpsc;

const LOGO_FILE: &str = "studio-logo.png";
const LOGO_MAX_SIDE: u32 = 256;
const COVER_FILE: &str = "studio-cover.jpg";
const COVER_MAX_SIDE: u32 = 1920;

async fn read_studio(database_dir: &Path) -> Option<Studio> {
    let text = tokio::fs::read_to_string(database_dir.join("studio.json"))
        .await
        .ok()?;
    serde_json::from_str(&text).ok()
}

pub(crate) async fn get_studio(state: &AppState, tx: &mpsc::UnboundedSender<ServerEvent>) {
    let studio = read_studio(&state.root.join("lumineria_database")).await;
    let _ = tx.send(ServerEvent::Studio {
        studio: studio.map(Box::new),
    });
}

/// Guarda la imagen reducida (PNG o JPEG según `file`) y devuelve su URL pública.
async fn save_image(
    database_dir: &Path,
    domain: &str,
    image: PackwizImage,
    file: &str,
    max_side: u32,
) -> Result<String, String> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let bytes = STANDARD
        .decode(&image.data_base64)
        .map_err(|_| "Imagen inválida.".to_string())?;
    let picture = image::load_from_memory(&bytes)
        .map_err(|e| format!("No pude leer la imagen: {e}"))?
        .thumbnail(max_side, max_side);
    let images = database_dir.join("images");
    tokio::fs::create_dir_all(&images)
        .await
        .map_err(|e| e.to_string())?;
    // JPEG no admite transparencia.
    let picture = if file.ends_with(".jpg") {
        image::DynamicImage::ImageRgb8(picture.to_rgb8())
    } else {
        picture
    };
    picture
        .save(images.join(file))
        .map_err(|e| format!("No pude guardar la imagen: {e}"))?;
    // `?v=` cambia con cada imagen para que no se quede el anterior en caché.
    Ok(format!("{domain}/images/{file}?v={}", bytes.len()))
}

async fn save_and_publish(
    state: &AppState,
    mut studio: Studio,
    logo: Option<PackwizImage>,
    cover: Option<PackwizImage>,
) -> Result<Studio, String> {
    let database_dir = state.root.join("lumineria_database");
    let target = state.publish_target.read().await.clone();
    let domain = super::packwiz::public_domain(state.domain.read().await.clone(), &target);
    tokio::fs::create_dir_all(&database_dir)
        .await
        .map_err(|e| e.to_string())?;

    let previous = read_studio(&database_dir).await.unwrap_or_default();
    studio.logo = match logo {
        Some(i) => save_image(&database_dir, &domain, i, LOGO_FILE, LOGO_MAX_SIDE).await?,
        None => previous.logo,
    };
    // `cover = "-"` pide quitar la portada.
    studio.cover = match cover {
        Some(i) => save_image(&database_dir, &domain, i, COVER_FILE, COVER_MAX_SIDE).await?,
        None if studio.cover == "-" => String::new(),
        None => previous.cover,
    };
    let studio = studio
        .sanitized()
        .ok_or_else(|| "El estudio necesita un nombre.".to_string())?;
    let json = serde_json::to_string_pretty(&studio).map_err(|e| e.to_string())?;
    tokio::fs::write(database_dir.join("studio.json"), json)
        .await
        .map_err(|e| e.to_string())?;
    crate::publisher::publish_studio(&target, &database_dir)
        .await
        .map_err(|e| format!("Guardado, pero no se pudo publicar: {e:#}"))?;
    Ok(studio)
}

pub(crate) async fn set_studio(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    studio: Studio,
    logo: Option<PackwizImage>,
    cover: Option<PackwizImage>,
) {
    let event = match save_and_publish(state, studio, logo, cover).await {
        Ok(studio) => {
            let _ = tx.send(ServerEvent::Ack {
                ok: true,
                message: Some("Estudio publicado".into()),
            });
            ServerEvent::Studio {
                studio: Some(Box::new(studio)),
            }
        }
        Err(message) => ServerEvent::Error { message },
    };
    let _ = tx.send(event);
}
