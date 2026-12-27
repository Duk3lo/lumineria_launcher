use anyhow::{Context, Result};
use lumineria_common::catalog::PackServer;
use protocol::PackServerUpdate;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use tokio::fs;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModpackEntry {
    #[serde(default)]
    pub bridge: lumineria_common::bridge::Bridge,
    pub title: String,
    pub mc_version: String,
    pub version_id: String,
    pub java_version: u32,
    pub loader_name: String,
    pub loader_url: String,
    pub packwiz_url: String,
    pub image: String,
    /// Pack destacado de "Jugar ahora" en el launcher.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub featured: bool,
    /// Servidor al que entra el launcher con este pack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<PackServer>,
    /// Marca propia del pack; sin ella el launcher usa la del estudio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub studio: Option<lumineria_common::studio::Studio>,
}

pub type Catalog = HashMap<String, ModpackEntry>;

/// Catálogo local, vacío si falta o no se puede leer. Solo para mostrar el estado.
pub fn read_catalog(database_dir: &Path) -> Catalog {
    std::fs::read_to_string(database_dir.join("modpacks.json"))
        .ok()
        .and_then(|data| serde_json::from_str(&data).ok())
        .unwrap_or_default()
}

/// Cambia una entrada ya publicada. Devuelve el catálogo anterior, para poder
/// deshacer con [`restore_catalog`], o `None` si `key` no está publicado.
pub async fn edit_catalog(
    database_dir: &Path,
    key: &str,
    edit: impl FnOnce(&mut Catalog),
) -> Result<Option<String>> {
    let path = database_dir.join("modpacks.json");
    if !path.try_exists()? {
        return Ok(None);
    }
    let previous = fs::read_to_string(&path).await?;
    let mut map: Catalog =
        serde_json::from_str(&previous).context("Catálogo incompatible o dañado")?;
    if !map.contains_key(key) {
        return Ok(None);
    }
    edit(&mut map);
    save_catalog(&path, &serde_json::to_string_pretty(&map)?).await?;
    Ok(Some(previous))
}

pub async fn restore_catalog(database_dir: &Path, previous: &str) -> Result<()> {
    save_catalog(&database_dir.join("modpacks.json"), previous).await
}

/// Destaca `key` (solo puede haber uno) o le quita el destacado.
pub fn set_featured(map: &mut Catalog, key: &str, featured: bool) {
    for (name, entry) in map.iter_mut() {
        if name == key {
            entry.featured = featured;
        } else if featured {
            entry.featured = false;
        }
    }
}

/// Solo los loaders que el launcher puede instalar en el cliente van a
/// modpacks.json. Acepta tanto `SERVER_TYPE` ("neoforge") como `loader_name`
/// ("NeoForge"). Paper, Folia, Velocity, Arclight, etc. son solo de servidor.
pub fn is_client_loader(name: &str) -> bool {
    ["forge", "neoforge", "fabric"]
        .iter()
        .any(|loader| name.eq_ignore_ascii_case(loader))
}

/// Entrada actual de `key` en modpacks.json, si existe.
pub async fn read_entry(database_dir: &Path, key: &str) -> Result<Option<ModpackEntry>> {
    let path = database_dir.join("modpacks.json");
    if !path.try_exists()? {
        return Ok(None);
    }
    let data = fs::read_to_string(path).await?;
    let mut map: HashMap<String, ModpackEntry> =
        serde_json::from_str(&data).context("Catálogo incompatible o dañado")?;
    Ok(map.remove(key))
}

async fn save_catalog(path: &Path, json: &str) -> Result<()> {
    let tmp = tempfile::NamedTempFile::new_in(path.parent().context("Ruta de catálogo inválida")?)?;
    fs::write(tmp.path(), json).await?;
    tmp.persist(path)?;
    Ok(())
}

/// Valores finales de `featured` y `server`: lo no indicado se conserva de la
/// entrada anterior; un servidor con dirección inválida se descarta.
pub fn resolve_publish_fields(
    previous: Option<&ModpackEntry>,
    featured: Option<bool>,
    server: &PackServerUpdate,
) -> (bool, Option<PackServer>) {
    let featured = featured.unwrap_or_else(|| previous.is_some_and(|p| p.featured));
    let server = match server {
        PackServerUpdate::Keep => previous.and_then(|p| p.server.clone()),
        PackServerUpdate::Set(s) => Some(s.clone()).filter(PackServer::is_valid),
        PackServerUpdate::Clear => None,
    };
    (featured, server)
}

pub async fn upsert_entry(database_dir: &Path, key: &str, entry: ModpackEntry) -> Result<()> {
    // Crear la carpeta lumineria_database si no existe
    fs::create_dir_all(database_dir).await?;
    let json_path = database_dir.join("modpacks.json");

    let mut map: HashMap<String, ModpackEntry> = if json_path.try_exists()? {
        let data = fs::read_to_string(&json_path).await?;
        serde_json::from_str(&data).context("Catálogo incompatible o dañado")?
    } else {
        HashMap::new()
    };

    // Solo un pack puede ser el destacado: el último en marcarse gana.
    if entry.featured {
        for other in map.values_mut() {
            other.featured = false;
        }
    }
    map.insert(key.to_string(), entry);
    // Limpia entradas antiguas de loaders de servidor publicadas antes del filtro.
    map.retain(|_, e| is_client_loader(&e.loader_name));

    let json = serde_json::to_string_pretty(&map)?;
    save_catalog(&json_path, &json).await?;
    Ok(())
}

pub async fn remove_entry(database_dir: &Path, key: &str) -> Result<bool> {
    let json_path = database_dir.join("modpacks.json");
    if !json_path.try_exists()? {
        return Ok(false);
    }
    let data = fs::read_to_string(&json_path).await?;
    let mut map: HashMap<String, ModpackEntry> =
        serde_json::from_str(&data).context("Catálogo incompatible o dañado")?;
    let existed = map.remove(key).is_some();
    if existed {
        let json = serde_json::to_string_pretty(&map)?;
        save_catalog(&json_path, &json).await?;
    }
    Ok(existed)
}
#[cfg(test)]
mod tests {
    use super::{is_client_loader, resolve_publish_fields, ModpackEntry};
    use lumineria_common::catalog::PackServer;
    use protocol::PackServerUpdate;

    const BASE: &str = r#""title":"T","mc_version":"1.21.1","version_id":"neoforge-21.1.1","java_version":21,"loader_name":"NeoForge","loader_url":"u","packwiz_url":"p","image":"i""#;

    #[test]
    fn entrada_antigua_sin_campos_nuevos_se_parsea() {
        let e: ModpackEntry = serde_json::from_str(&format!("{{{BASE}}}")).unwrap();
        assert!(!e.featured);
        assert!(e.server.is_none());
        let out = serde_json::to_string(&e).unwrap();
        assert!(!out.contains("featured") && !out.contains("server"));
    }

    fn previa() -> ModpackEntry {
        let json = format!(
            r#"{{{BASE},"featured":true,"server":{{"address":"mc.lumineria.org","port":25570}}}}"#
        );
        serde_json::from_str(&json).unwrap()
    }

    #[test]
    fn republicar_sin_campos_conserva_featured_y_server() {
        let prev = previa();
        let (f, s) = resolve_publish_fields(Some(&prev), None, &PackServerUpdate::Keep);
        assert!(f);
        assert_eq!(s, prev.server);
    }

    #[test]
    fn desmarcar_explicitamente_quita_featured_y_server() {
        let prev = previa();
        let (f, s) = resolve_publish_fields(Some(&prev), Some(false), &PackServerUpdate::Clear);
        assert!(!f);
        assert!(s.is_none());
    }

    #[test]
    fn set_cambia_el_servidor_y_sin_previa_no_hay_nada() {
        let nuevo = PackServer {
            address: "otro.net".into(),
            port: 1234,
        };
        let (_, s) =
            resolve_publish_fields(Some(&previa()), None, &PackServerUpdate::Set(nuevo.clone()));
        assert_eq!(s, Some(nuevo));
        assert_eq!(
            resolve_publish_fields(None, None, &PackServerUpdate::Keep),
            (false, None)
        );
    }

    #[test]
    fn entrada_con_destacado_y_servidor_se_parsea() {
        let json = format!(
            r#"{{{BASE},"featured":true,"server":{{"address":"mc.lumineria.org","port":25570}}}}"#
        );
        let e: ModpackEntry = serde_json::from_str(&json).unwrap();
        assert!(e.featured);
        assert_eq!(
            e.server,
            Some(PackServer {
                address: "mc.lumineria.org".into(),
                port: 25570
            })
        );
    }

    #[test]
    fn only_client_loaders_are_published() {
        for name in ["forge", "NeoForge", "Fabric"] {
            assert!(is_client_loader(name), "{name} debería publicarse");
        }
        for name in ["paper", "Velocity", "folia", "arclight", "purpur", ""] {
            assert!(!is_client_loader(name), "{name} no debería publicarse");
        }
    }
}

#[tokio::test]
async fn conserva_catalogo_incompatible() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("modpacks.json");
    let old = r#"{"evento":{"bridge":{"mode":"futuro"}}}"#;
    fs::write(&file, old).await.unwrap();
    let entry=serde_json::from_str(r#"{"title":"T","mc_version":"1.21.1","version_id":"v","java_version":21,"loader_name":"Fabric","loader_url":"","packwiz_url":"p","image":""}"#).unwrap();
    assert!(upsert_entry(temp.path(), "nuevo", entry).await.is_err());
    assert_eq!(fs::read_to_string(file).await.unwrap(), old);
}
