use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::LauncherError;
use crate::{net, pathguard};

fn flatpak_minecraft_dir() -> Option<PathBuf> {
    std::env::var_os("FLATPAK_ID")?;
    let data_home = std::env::var_os("XDG_DATA_HOME")?;
    let dir = PathBuf::from(data_home).join(".minecraft");
    fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

#[tauri::command]
pub fn get_minecraft_default_path() -> String {
    if let Some(dir) = flatpak_minecraft_dir() {
        dir.to_string_lossy().to_string()
    } else if cfg!(target_os = "windows") {
        PathBuf::from(std::env::var("APPDATA").unwrap_or_default())
            .join(".minecraft")
            .to_string_lossy()
            .to_string()
    } else if cfg!(target_os = "macos") {
        PathBuf::from(std::env::var("HOME").unwrap_or_default())
            .join("Library/Application Support/minecraft")
            .to_string_lossy()
            .to_string()
    } else {
        PathBuf::from(std::env::var("HOME").unwrap_or_default())
            .join(".minecraft")
            .to_string_lossy()
            .to_string()
    }
}

#[tauri::command]
pub async fn load_profiles(base_dir: String) -> Result<Value, LauncherError> {
    let path = PathBuf::from(&base_dir).join("profiles.json");
    if !path.exists() {
        tokio::fs::create_dir_all(&base_dir).await?;

        let default_profiles = serde_json::json!({});
        tokio::fs::write(
            &path,
            serde_json::to_string_pretty(&default_profiles).unwrap(),
        )
        .await?;
        return Ok(default_profiles);
    }
    let data = tokio::fs::read_to_string(&path).await?;
    let mut profiles: Value = serde_json::from_str(&data)?;
    migrate_profiles(&mut profiles)?;
    Ok(profiles)
}

fn migrate_profiles(profiles: &mut Value) -> Result<(), LauncherError> {
    let entries = profiles
        .as_object_mut()
        .ok_or_else(|| LauncherError::Validation("Se esperaba un mapa de perfiles.".into()))?;
    for profile in entries.values_mut() {
        if let Some(mc) = profile["mc_version"].as_str() {
            if profile.get("java_auto").is_none() {
                // En perfiles antiguos solo inferimos la selección automática si coincide con la recomendación histórica.
                profile["java_auto"] = Value::Bool(
                    profile["java_version"].is_null()
                        || profile["java_version"] == lumineria_common::java::java_major_for(mc),
                );
            }
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn save_profile(
    base_dir: String,
    profile_id: String,
    profile_data: Value,
) -> Result<(), LauncherError> {
    let path = PathBuf::from(&base_dir).join("profiles.json");
    tokio::fs::create_dir_all(&base_dir).await?;

    let mut profiles: Value = if path.exists() {
        let data = tokio::fs::read_to_string(&path).await?;
        serde_json::from_str(&data)?
    } else {
        serde_json::json!({})
    };

    if !profiles.is_object() || !profile_data.is_object() {
        return Err(LauncherError::Validation(
            "Formato de perfiles inválido. Se conservó el original.".into(),
        ));
    }
    profiles[&profile_id] = profile_data;
    let mut tmp = tempfile::NamedTempFile::new_in(&base_dir)?;
    serde_json::to_writer_pretty(&mut tmp, &profiles)?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// Catálogo que viaja dentro del launcher: con él se abre al instante y sin red.
/// Cada release lo regenera con el `modpacks.json` publicado.
const EMBEDDED_CATALOG: &str = include_str!("../../default-catalog.json");
/// Mientras la copia en disco sea más joven que esto no se pregunta al servidor.
const CATALOG_FRESH_SECS: u64 = 30 * 60;
/// Tope de espera a la red; pasado el tiempo se usa lo que ya hay.
const CATALOG_NETWORK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(4);

fn embedded_catalog() -> Value {
    serde_json::from_str(EMBEDDED_CATALOG).unwrap_or_else(|_| serde_json::json!({}))
}

/// Copia guardada en disco y su antigüedad en segundos.
fn read_catalog_cache(path: &Path) -> Option<(Value, u64)> {
    let value: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let age = std::fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .elapsed()
        .map(|d| d.as_secs())
        .unwrap_or(u64::MAX);
    value.is_object().then_some((value, age))
}

/// Catálogo oficial sin esperas largas: copia reciente → servidor (máx. 4 s) → copia vieja → el incluido.
#[tauri::command]
pub async fn fetch_official_modpacks(
    base_dir: String,
    force: Option<bool>,
) -> Result<Value, LauncherError> {
    fetch_catalog(base_dir, force.unwrap_or(false)).await
}

/// Con `force` se ignora la copia reciente y se pregunta al servidor (botón «Actualizar»).
pub async fn fetch_catalog(base_dir: String, force: bool) -> Result<Value, LauncherError> {
    let base = PathBuf::from(&base_dir);
    let config_path = base.join("launcher_config.json");
    if !config_path.exists() {
        tokio::fs::create_dir_all(&base).await?;
        let default_config = serde_json::json!({ "api_url": net::modpacks_api_url() });
        tokio::fs::write(
            &config_path,
            serde_json::to_string_pretty(&default_config).unwrap(),
        )
        .await?;
    }
    let cache_path = base.join("catalog_cache.json");
    let cached = read_catalog_cache(&cache_path);
    if let Some((value, age)) = &cached {
        if !force && *age < CATALOG_FRESH_SECS {
            return Ok(value.clone());
        }
    }

    let config: Value = tokio::fs::read_to_string(&config_path)
        .await
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    // El api_url guardado (si lo cambió el usuario) se prueba primero; luego los espejos.
    // Con un estudio elegido solo vale su catálogo: nada de mezclarlo con el predeterminado.
    let studio = crate::instance::studio::chosen_base(&base).await;
    let mirrors = match &studio {
        Some(url) => vec![format!("{url}/modpacks.json")],
        None => net::mirror_order(config["api_url"].as_str(), net::modpacks_api_urls()),
    };
    let fetched = tokio::time::timeout(
        CATALOG_NETWORK_TIMEOUT,
        net::fetch_json_from_mirrors(net::http_client(), &mirrors),
    )
    .await;
    match fetched {
        Ok(Ok(value)) if value.is_object() => {
            if let Ok(text) = serde_json::to_string(&value) {
                let _ = tokio::fs::write(&cache_path, text).await;
            }
            Ok(value)
        }
        _ => Ok(cached.map(|(v, _)| v).unwrap_or_else(|| match studio {
            Some(_) => serde_json::json!({}),
            None => embedded_catalog(),
        })),
    }
}

#[tauri::command]
pub async fn get_installed_vanilla_versions() -> Result<Value, LauncherError> {
    let mc_path = PathBuf::from(get_minecraft_default_path()).join("versions");
    let mut installed = serde_json::json!({});

    if mc_path.exists() {
        if let Ok(entries) = fs::read_dir(mc_path) {
            for entry in entries.flatten() {
                let id = entry.file_name().to_string_lossy().to_string();
                let json_path = entry.path().join(format!("{}.json", id));

                if json_path.exists() {
                    installed[&id] = serde_json::json!({
                        "title": format!("Vanilla {}", id),
                        "mc_version": id,
                        "version_id": id,
                        "loader_name": "Vanilla",
                        "is_local": true
                    });
                }
            }
        }
    }
    Ok(installed)
}

#[tauri::command]
pub async fn delete_profile(
    app: tauri::AppHandle,
    base_dir: String,
    profile_id: String,
) -> Result<(), LauncherError> {
    pathguard::validate_id(&profile_id).map_err(LauncherError::Validation)?;
    let base_dir = pathguard::ensure_within_str(&base_dir, &[pathguard::app_base_dir(&app)])
        .map_err(LauncherError::Validation)?;
    let path = base_dir.join("profiles.json");
    if path.exists() {
        let data = tokio::fs::read_to_string(&path).await?;
        let mut profiles: Value = serde_json::from_str(&data)?;

        if let Some(obj) = profiles.as_object_mut() {
            obj.remove(&profile_id);
        }

        tokio::fs::write(&path, serde_json::to_string_pretty(&profiles).unwrap()).await?;
    }
    let instances_dir = base_dir.join("instances");
    let instance_path =
        pathguard::ensure_within(&instances_dir.join(&profile_id), &[instances_dir])
            .map_err(LauncherError::Validation)?;
    if instance_path.exists() {
        tokio::fs::remove_dir_all(&instance_path).await?;
    }
    Ok(())
}

#[tauri::command]
pub async fn fetch_neoforge_versions() -> Result<Vec<String>, LauncherError> {
    Ok(lumineria_common::loaders::fetch_neoforge_versions(net::http_client()).await?)
}

#[tauri::command]
pub async fn fetch_forge_versions() -> Result<Value, LauncherError> {
    Ok(lumineria_common::loaders::fetch_forge_versions(net::http_client()).await?)
}

#[tauri::command]
pub async fn load_launcher_config(base_dir: String) -> Result<Value, LauncherError> {
    let config_path = PathBuf::from(&base_dir).join("launcher_config.json");
    if !config_path.exists() {
        tokio::fs::create_dir_all(&base_dir).await?;

        let default_config = serde_json::json!({ "api_url": net::modpacks_api_url() });
        tokio::fs::write(
            &config_path,
            serde_json::to_string_pretty(&default_config).unwrap(),
        )
        .await?;
        return Ok(default_config);
    }
    let data = tokio::fs::read_to_string(&config_path).await?;
    Ok(serde_json::from_str(&data)?)
}

#[tauri::command]
pub async fn save_launcher_config(base_dir: String, api_url: String) -> Result<(), LauncherError> {
    let config_path = PathBuf::from(&base_dir).join("launcher_config.json");
    tokio::fs::create_dir_all(&base_dir).await?;

    let config = serde_json::json!({ "api_url": api_url });
    tokio::fs::write(&config_path, serde_json::to_string_pretty(&config).unwrap()).await?;
    Ok(())
}

#[tauri::command]
pub async fn delete_vanilla_version(version_id: String) -> Result<(), LauncherError> {
    pathguard::validate_id(&version_id).map_err(LauncherError::Validation)?;
    let versions_dir = PathBuf::from(get_minecraft_default_path()).join("versions");
    let path = pathguard::ensure_within(&versions_dir.join(&version_id), &[versions_dir])
        .map_err(LauncherError::Validation)?;
    if path.exists() {
        tokio::fs::remove_dir_all(&path).await?;
    }
    Ok(())
}

#[tauri::command]
pub async fn cleanup_old_version(
    app: tauri::AppHandle,
    instance_dir: String,
    old_version_id: String,
) -> Result<(), LauncherError> {
    pathguard::validate_id(&old_version_id).map_err(LauncherError::Validation)?;
    let instance_dir = pathguard::ensure_within_str(&instance_dir, &pathguard::allowed_roots(&app))
        .map_err(LauncherError::Validation)?;
    let versions_dir = instance_dir.join("versions");
    let path = pathguard::ensure_within(&versions_dir.join(&old_version_id), &[versions_dir])
        .map_err(LauncherError::Validation)?;
    if path.exists() {
        tokio::fs::remove_dir_all(&path).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn el_catalogo_incluido_es_valido_y_trae_el_pack() {
        let c = embedded_catalog();
        let pack = &c["kondra-creations"];
        assert!(pack["packwiz_url"]
            .as_str()
            .unwrap()
            .starts_with("https://"));
        assert!(!pack["packwiz_url"].as_str().unwrap().contains("localhost"));
    }

    #[test]
    fn copia_en_disco_solo_si_es_un_objeto() {
        let dir = std::env::temp_dir().join(format!("lum-cat-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ok = dir.join("ok.json");
        std::fs::write(&ok, r#"{"a":{}}"#).unwrap();
        let (v, age) = read_catalog_cache(&ok).unwrap();
        assert!(v.get("a").is_some() && age < 60);
        let mal = dir.join("mal.json");
        std::fs::write(&mal, "[1]").unwrap();
        assert!(read_catalog_cache(&mal).is_none());
        assert!(read_catalog_cache(&dir.join("no.json")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    fn tmp(name: &str) -> String {
        let d = std::env::temp_dir().join(format!("lum_prof_{}_{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.to_string_lossy().to_string()
    }

    #[tokio::test]
    async fn load_profiles_crea_archivo_vacio() {
        let dir = tmp("load");
        let v = load_profiles(dir.clone()).await.unwrap();
        assert_eq!(v, serde_json::json!({}));
        assert!(PathBuf::from(&dir).join("profiles.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn save_profile_persiste_y_protege_json_corrupto() {
        let dir = tmp("save");
        save_profile(dir.clone(), "a".into(), serde_json::json!({ "x": 1 }))
            .await
            .unwrap();
        save_profile(dir.clone(), "b".into(), serde_json::json!({ "y": 2 }))
            .await
            .unwrap();
        let v = load_profiles(dir.clone()).await.unwrap();
        assert_eq!(v["a"]["x"], 1);
        assert_eq!(v["b"]["y"], 2);

        std::fs::write(PathBuf::from(&dir).join("profiles.json"), "{roto").unwrap();
        assert!(load_profiles(dir.clone()).await.is_err());
        assert!(save_profile(dir.clone(), "c".into(), serde_json::json!({}))
            .await
            .is_err());
        assert_eq!(
            std::fs::read(PathBuf::from(&dir).join("profiles.json")).unwrap(),
            b"{roto"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn launcher_config_roundtrip() {
        let dir = tmp("cfg");
        let c = load_launcher_config(dir.clone()).await.unwrap();
        assert!(c["api_url"].is_string());
        save_launcher_config(dir.clone(), "http://x/m.json".into())
            .await
            .unwrap();
        let c = load_launcher_config(dir.clone()).await.unwrap();
        assert_eq!(c["api_url"], "http://x/m.json");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn migracion_idempotente_conserva_java_y_campos_desconocidos() {
    let mut profiles = serde_json::json!({"a":{"mc_version":"22w13oneblockatatime","java_version":21,"x":42},"b":{"mc_version":"1.20.1","java_version":21},"c":{"mc_version":"1.21.1","java_version":21,"java_auto":false}});
    migrate_profiles(&mut profiles).unwrap();
    assert_eq!(profiles["a"]["java_auto"], true);
    assert_eq!(profiles["a"]["x"], 42);
    assert_eq!(profiles["b"]["java_auto"], false);
    assert_eq!(profiles["c"]["java_auto"], false);
    let first = profiles.clone();
    migrate_profiles(&mut profiles).unwrap();
    assert_eq!(profiles, first);
}
