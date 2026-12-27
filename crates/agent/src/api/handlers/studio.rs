//! Marca del estudio, general (`studio.json`) o de un pack, y pack destacado.

use super::super::state::AppState;
use crate::installer::packwiz_db;
use crate::publication;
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

pub(crate) async fn get_studio(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: Option<String>,
) {
    let own = id
        .as_ref()
        .and_then(|id| publication::read_brand(&state.root.join(id)));
    let inherited = id.is_some() && own.is_none();
    let studio = match own {
        Some(own) => Some(own),
        None => read_studio(&state.root.join("lumineria_database")).await,
    };
    let _ = tx.send(ServerEvent::Studio {
        id,
        inherited,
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

/// Clave pública del pack: la de su publicación o, si no está publicado, su id.
fn pack_key(dir: &Path, id: &str, database_dir: &Path) -> String {
    publication::describe(dir, id, &packwiz_db::read_catalog(database_dir))
        .map_or_else(|| id.to_string(), |p| p.key)
}

/// Cambia el catálogo y lo publica. Si no se puede publicar, deja el anterior.
/// Devuelve `false` si el pack aún no está publicado.
async fn publish_edit(
    state: &AppState,
    key: &str,
    edit: impl FnOnce(&mut packwiz_db::Catalog),
) -> Result<bool, String> {
    let database_dir = state.root.join("lumineria_database");
    let Some(previous) = packwiz_db::edit_catalog(&database_dir, key, edit)
        .await
        .map_err(|e| format!("{e:#}"))?
    else {
        return Ok(false);
    };
    let target = state.publish_target.read().await.clone();
    if let Err(e) = crate::publisher::publish_catalog(&target, &database_dir, "modpacks.json").await
    {
        packwiz_db::restore_catalog(&database_dir, &previous)
            .await
            .map_err(|e| format!("{e:#}"))?;
        return Err(format!("No se pudo publicar el catálogo: {e:#}"));
    }
    Ok(true)
}

pub(crate) async fn set_featured(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    featured: bool,
) {
    let key = pack_key(
        &state.root.join(&id),
        &id,
        &state.root.join("lumineria_database"),
    );
    let edit = |map: &mut packwiz_db::Catalog| packwiz_db::set_featured(map, &key, featured);
    let event = match publish_edit(state, &key, edit).await {
        Ok(true) => ServerEvent::Ack {
            ok: true,
            message: Some(if featured {
                format!("{id} es ahora el pack destacado")
            } else {
                format!("{id} ya no está destacado")
            }),
        },
        Ok(false) => ServerEvent::Error {
            message: format!("{id} todavía no está publicado."),
        },
        Err(message) => ServerEvent::Error { message },
    };
    let _ = tx.send(event);
}

async fn save_and_publish(
    state: &AppState,
    id: Option<&str>,
    mut studio: Studio,
    logo: Option<PackwizImage>,
    cover: Option<PackwizImage>,
) -> Result<(), String> {
    let database_dir = state.root.join("lumineria_database");
    let pack_dir = id.map(|id| state.root.join(id));
    if let Some(dir) = &pack_dir {
        if !dir.join("server.env").is_file() {
            return Err("Ese modpack no existe.".into());
        }
    }
    let target = state.publish_target.read().await.clone();
    let domain = super::packwiz::public_domain(state.domain.read().await.clone(), &target);
    tokio::fs::create_dir_all(&database_dir)
        .await
        .map_err(|e| e.to_string())?;

    let brand = if id.is_some() && studio.name.trim().is_empty() {
        None
    } else {
        let previous = match pack_dir.as_deref().and_then(publication::read_brand) {
            Some(own) => own,
            None => read_studio(&database_dir).await.unwrap_or_default(),
        };
        let (logo_file, cover_file) = match id {
            Some(id) => (
                format!("studio-logo-{id}.png"),
                format!("studio-cover-{id}.jpg"),
            ),
            None => (LOGO_FILE.to_string(), COVER_FILE.to_string()),
        };
        studio.logo = match logo {
            Some(i) => save_image(&database_dir, &domain, i, &logo_file, LOGO_MAX_SIDE).await?,
            None => previous.logo,
        };
        // `cover = "-"` pide quitar la portada.
        studio.cover = match cover {
            Some(i) => save_image(&database_dir, &domain, i, &cover_file, COVER_MAX_SIDE).await?,
            None if studio.cover == "-" => String::new(),
            None => previous.cover,
        };
        let valid = studio.sanitized();
        Some(valid.ok_or_else(|| "El estudio necesita un nombre.".to_string())?)
    };

    if let (Some(id), Some(dir)) = (id, &pack_dir) {
        publication::save_brand(dir, brand.as_ref()).map_err(|e| e.to_string())?;
        let key = pack_key(dir, id, &database_dir);
        let edit = |map: &mut packwiz_db::Catalog| {
            if let Some(entry) = map.get_mut(&key) {
                entry.studio = brand;
            }
        };
        // Sin publicar todavía, la marca sale con el pack.
        return publish_edit(state, &key, edit).await.map(|_| ());
    }
    let json = serde_json::to_string_pretty(&brand).map_err(|e| e.to_string())?;
    tokio::fs::write(database_dir.join("studio.json"), json)
        .await
        .map_err(|e| e.to_string())?;
    crate::publisher::publish_catalog(&target, &database_dir, "studio.json")
        .await
        .map_err(|e| format!("Guardado, pero no se pudo publicar: {e:#}"))
}

pub(crate) async fn set_studio(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: Option<String>,
    studio: Studio,
    logo: Option<PackwizImage>,
    cover: Option<PackwizImage>,
) {
    match save_and_publish(state, id.as_deref(), studio, logo, cover).await {
        Ok(()) => {
            let _ = tx.send(ServerEvent::Ack {
                ok: true,
                message: Some("Marca guardada".into()),
            });
            get_studio(state, tx, id).await;
        }
        Err(message) => {
            let _ = tx.send(ServerEvent::Error { message });
        }
    }
}
