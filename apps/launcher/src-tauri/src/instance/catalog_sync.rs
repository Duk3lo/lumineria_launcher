//! Sincroniza los perfiles instalados con el catálogo oficial (`modpacks.json`).
//!
//! La lógica de mezcla es pura (`merge_entry`, `resolve_loader`) para poder
//! probarla; el comando solo orquesta red y disco.

use serde_json::{Map, Value};

use crate::error::LauncherError;
use crate::instance::profiles;
use crate::{net, pathguard};

const FIELDS_TO_SYNC: [&str; 9] = [
    "bridge",
    "title",
    "mc_version",
    "version_id",
    "java_version",
    "loader_name",
    "loader_url",
    "packwiz_url",
    "image",
];

/// Resultado de mezclar un perfil local con su entrada remota.
#[derive(Debug, PartialEq)]
pub struct Merge {
    pub merged: Value,
    /// Versión local anterior a limpiar (cambió versión, loader o Java).
    pub cleanup_version: Option<String>,
}

/// Resuelve la última build de NeoForge/Forge para una versión de Minecraft.
/// `neoforge` viene de más reciente a más antigua; `forge`, de más antigua a más
/// reciente. Devuelve `(version_id, loader_url)`.
pub fn resolve_loader(
    loader_name: &str,
    mc_version: &str,
    neoforge: &[String],
    forge: &Value,
) -> Option<(String, String)> {
    match loader_name.to_lowercase().as_str() {
        "neoforge" => {
            let prefix = format!(
                "{}.",
                lumineria_common::loaders::mc_version_to_neoforge_prefix(mc_version)
            );
            let build = neoforge.iter().find(|v| v.starts_with(&prefix))?;
            Some((
                format!("neoforge-{build}"),
                format!(
                    "https://maven.neoforged.net/releases/net/neoforged/neoforge/{build}/neoforge-{build}-installer.jar"
                ),
            ))
        }
        "forge" => {
            let full = forge.get(mc_version)?.as_array()?.last()?.as_str()?;
            let only = full.strip_prefix(&format!("{mc_version}-")).unwrap_or(full);
            Some((
                format!("{mc_version}-forge-{only}"),
                format!(
                    "https://maven.minecraftforge.net/net/minecraftforge/forge/{full}/forge-{full}-installer.jar"
                ),
            ))
        }
        _ => None,
    }
}

fn needs_resolution(remote: &Value) -> bool {
    remote.get("version_id").is_none_or(|v| v.is_null())
        || remote.get("loader_url").is_none_or(|v| v.is_null())
        || remote["version_id"] == ""
        || remote["loader_url"] == ""
}

/// Mezcla `remote` (ya resuelto) sobre `local`. Devuelve `None` si el perfil ya
/// estaba migrado y al día.
pub fn merge_entry(local: &Value, remote: &Value) -> Option<Merge> {
    let was_official = local["is_official"] == true;
    let mut merged = local.clone();
    let mut changed = false;

    for field in FIELDS_TO_SYNC {
        match remote.get(field) {
            Some(r) if !r.is_null() && r != &local[field] => {
                merged[field] = r.clone();
                changed = true;
            }
            _ => {}
        }
    }
    merged["is_official"] = Value::Bool(true);

    if !changed && was_official {
        return None;
    }

    let differs = |f: &str| !remote[f].is_null() && remote[f] != local[f];
    let cleanup_version =
        if differs("version_id") || differs("loader_name") || differs("java_version") {
            local["version_id"].as_str().map(str::to_string)
        } else {
            None
        };
    Some(Merge {
        merged,
        cleanup_version,
    })
}

/// Cachés perezosas de las listas de versiones de los loaders.
#[derive(Default)]
struct LoaderLists {
    neoforge: Option<Vec<String>>,
    forge: Option<Value>,
}

async fn resolve_remote(remote: &Value, lists: &mut LoaderLists) -> Result<Value, LauncherError> {
    if !needs_resolution(remote) {
        return Ok(remote.clone());
    }
    let loader = remote["loader_name"].as_str().unwrap_or("");
    let mc = remote["mc_version"].as_str().unwrap_or("");
    let client = net::http_client();
    match loader.to_lowercase().as_str() {
        "neoforge" if lists.neoforge.is_none() => {
            lists.neoforge =
                Some(lumineria_common::loaders::fetch_neoforge_versions(client).await?);
        }
        "forge" if lists.forge.is_none() => {
            lists.forge = Some(lumineria_common::loaders::fetch_forge_versions(client).await?);
        }
        _ => {}
    }
    let neoforge = lists.neoforge.clone().unwrap_or_default();
    let forge = lists.forge.clone().unwrap_or(Value::Null);
    let (version_id, loader_url) =
        resolve_loader(loader, mc, &neoforge, &forge).ok_or_else(|| {
            LauncherError::NotFound(format!(
                "No se encontró ninguna build de {loader} para Minecraft {mc}"
            ))
        })?;
    let mut out = remote.clone();
    out["version_id"] = Value::String(version_id);
    out["loader_url"] = Value::String(loader_url);
    Ok(out)
}

/// Actualiza en disco los perfiles instalados que existan en el catálogo.
/// Devuelve los ids modificados. Un fallo en un perfil no detiene el resto.
#[tauri::command]
pub async fn sync_profiles_from_catalog(
    app: tauri::AppHandle,
    base_dir: String,
) -> Result<Vec<String>, LauncherError> {
    let database = profiles::fetch_catalog(base_dir.clone(), false).await?;
    let local = profiles::load_profiles(base_dir.clone()).await?;
    let local: Map<String, Value> = local.as_object().cloned().unwrap_or_default();

    let mut lists = LoaderLists::default();
    let mut updated = Vec::new();

    for (id, profile) in &local {
        if pathguard::validate_id(id).is_err() {
            continue;
        }
        let Some(remote) = database.get(id) else {
            continue;
        };

        let remote = match resolve_remote(remote, &mut lists).await {
            Ok(r) => r,
            Err(e) => {
                eprintln!("[sync] no se pudo resolver {id}: {e}");
                continue;
            }
        };
        let Some(merge) = merge_entry(profile, &remote) else {
            continue;
        };

        if let Some(old) = merge.cleanup_version {
            let instance_dir = if profile["is_local"] == true {
                profiles::get_minecraft_default_path()
            } else {
                std::path::Path::new(&base_dir)
                    .join("instances")
                    .join(id)
                    .to_string_lossy()
                    .to_string()
            };
            if let Err(e) = profiles::cleanup_old_version(app.clone(), instance_dir, old).await {
                eprintln!("[sync] no se pudo limpiar la versión anterior de {id}: {e}");
            }
        }
        profiles::save_profile(base_dir.clone(), id.clone(), merge.merged).await?;
        updated.push(id.clone());
    }
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn resuelve_neoforge_y_forge() {
        let neo = vec![
            "21.1.90".to_string(),
            "21.1.5".to_string(),
            "21.0.3".to_string(),
        ];
        let (id, url) = resolve_loader("NeoForge", "1.21.1", &neo, &Value::Null).unwrap();
        assert_eq!(id, "neoforge-21.1.90");
        assert!(url.ends_with("neoforge-21.1.90-installer.jar"));
        assert!(resolve_loader("neoforge", "1.19", &neo, &Value::Null).is_none());

        let forge = json!({ "1.20.1": ["1.20.1-47.2.0", "1.20.1-47.3.0"] });
        let (id, url) = resolve_loader("forge", "1.20.1", &[], &forge).unwrap();
        assert_eq!(id, "1.20.1-forge-47.3.0");
        assert!(url.contains("forge/1.20.1-47.3.0/forge-1.20.1-47.3.0-installer.jar"));
        assert!(resolve_loader("forge", "1.7", &[], &forge).is_none());
        assert!(resolve_loader("fabric", "1.20.1", &[], &forge).is_none());
    }

    #[test]
    fn merge_migra_perfil_no_oficial_aunque_no_cambie_nada() {
        let local = json!({ "title": "A", "version_id": "v1" });
        let remote = json!({ "title": "A", "version_id": "v1" });
        let m = merge_entry(&local, &remote).unwrap();
        assert_eq!(m.merged["is_official"], true);
        assert_eq!(m.cleanup_version, None);
    }

    #[test]
    fn merge_omite_perfil_oficial_al_dia() {
        let local = json!({ "title": "A", "is_official": true });
        assert!(merge_entry(&local, &json!({ "title": "A" })).is_none());
    }

    #[test]
    fn merge_actualiza_campos_y_pide_limpiar_version_anterior() {
        let local = json!({ "title": "A", "version_id": "v1", "is_official": true, "extra": 7 });
        let remote = json!({ "title": "B", "version_id": "v2", "image": "i.png" });
        let m = merge_entry(&local, &remote).unwrap();
        assert_eq!(m.merged["title"], "B");
        assert_eq!(m.merged["version_id"], "v2");
        assert_eq!(m.merged["image"], "i.png");
        assert_eq!(m.merged["extra"], 7);
        assert_eq!(m.cleanup_version.as_deref(), Some("v1"));
    }

    #[test]
    fn merge_sin_cambio_de_version_no_limpia() {
        let local = json!({ "title": "A", "version_id": "v1", "is_official": true });
        let m = merge_entry(&local, &json!({ "title": "C", "version_id": "v1" })).unwrap();
        assert_eq!(m.cleanup_version, None);
    }
}
