use serde_json::Value;
use std::fs;
use std::path::PathBuf;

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
        tokio::fs::write(&path, serde_json::to_string_pretty(&default_profiles).unwrap())
            .await
            ?;
        return Ok(default_profiles);
    }
    let data = tokio::fs::read_to_string(&path).await?;
    Ok(serde_json::from_str(&data)?)
}

#[tauri::command]
pub async fn save_profile(base_dir: String, profile_id: String, profile_data: Value) -> Result<(), LauncherError> {
    let path = PathBuf::from(&base_dir).join("profiles.json");
    tokio::fs::create_dir_all(&base_dir).await?;
    
    let mut profiles: Value = if path.exists() {
        let data = tokio::fs::read_to_string(&path).await.unwrap_or_default();
        serde_json::from_str(&data).unwrap_or(serde_json::json!({}))
    } else {
        serde_json::json!({})
    };

    profiles[&profile_id] = profile_data;
    tokio::fs::write(&path, serde_json::to_string_pretty(&profiles).unwrap())
        .await
        ?;
    Ok(())
}

#[tauri::command]
pub async fn fetch_official_modpacks(base_dir: String) -> Result<Value, LauncherError> {
    let config_path = PathBuf::from(&base_dir).join("launcher_config.json");
    if !config_path.exists() {
        tokio::fs::create_dir_all(&base_dir).await?;
        let default_config = serde_json::json!({ "api_url": net::modpacks_api_url() });
        tokio::fs::write(&config_path, serde_json::to_string_pretty(&default_config).unwrap())
            .await
            ?;
    }
    let config_data = tokio::fs::read_to_string(&config_path).await?;
    let config: Value = serde_json::from_str(&config_data)?;
    
    let url = config["api_url"].as_str().unwrap_or(net::modpacks_api_url());

    let response = net::http_client()
        .get(url)
        .send()
        .await
        .map_err(|e| LauncherError::Network(format!("Sin conexión: {}", e)))?;

    if !response.status().is_success() {
        return Err(LauncherError::Network(format!(
            "El servidor respondió con error: {}",
            response.status()
        )));
    }
    let data: Value = response.json().await.map_err(|e| LauncherError::Network(format!("JSON inválido: {}", e)))?;
    Ok(data)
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
    let base_dir = pathguard::ensure_within_str(&base_dir, &[pathguard::app_base_dir(&app)]).map_err(LauncherError::Validation)?;
    let path = base_dir.join("profiles.json");
    if path.exists() {
        let data = tokio::fs::read_to_string(&path).await?;
        let mut profiles: Value = serde_json::from_str(&data)?;

        if let Some(obj) = profiles.as_object_mut() {
            obj.remove(&profile_id);
        }

        tokio::fs::write(&path, serde_json::to_string_pretty(&profiles).unwrap())
            .await
            ?;
    }
    let instances_dir = base_dir.join("instances");
    let instance_path = pathguard::ensure_within(&instances_dir.join(&profile_id), &[instances_dir]).map_err(LauncherError::Validation)?;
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
        tokio::fs::write(&config_path, serde_json::to_string_pretty(&default_config).unwrap())
            .await
            ?;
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
    tokio::fs::write(&config_path, serde_json::to_string_pretty(&config).unwrap())
        .await
        ?;
    Ok(())
}

#[tauri::command]
pub async fn delete_vanilla_version(version_id: String) -> Result<(), LauncherError> {
    pathguard::validate_id(&version_id).map_err(LauncherError::Validation)?;
    let versions_dir = PathBuf::from(get_minecraft_default_path()).join("versions");
    let path = pathguard::ensure_within(&versions_dir.join(&version_id), &[versions_dir]).map_err(LauncherError::Validation)?;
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
    let instance_dir = pathguard::ensure_within_str(&instance_dir, &pathguard::allowed_roots(&app)).map_err(LauncherError::Validation)?;
    let versions_dir = instance_dir.join("versions");
    let path = pathguard::ensure_within(&versions_dir.join(&old_version_id), &[versions_dir]).map_err(LauncherError::Validation)?;
    if path.exists() {
        tokio::fs::remove_dir_all(&path).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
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
    async fn save_profile_persiste_y_tolera_json_corrupto() {
        let dir = tmp("save");
        save_profile(dir.clone(), "a".into(), serde_json::json!({ "x": 1 })).await.unwrap();
        save_profile(dir.clone(), "b".into(), serde_json::json!({ "y": 2 })).await.unwrap();
        let v = load_profiles(dir.clone()).await.unwrap();
        assert_eq!(v["a"]["x"], 1);
        assert_eq!(v["b"]["y"], 2);

        std::fs::write(PathBuf::from(&dir).join("profiles.json"), "{roto").unwrap();
        assert!(load_profiles(dir.clone()).await.is_err());
        save_profile(dir.clone(), "c".into(), serde_json::json!(true)).await.unwrap();
        let v = load_profiles(dir.clone()).await.unwrap();
        assert_eq!(v["c"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn launcher_config_roundtrip() {
        let dir = tmp("cfg");
        let c = load_launcher_config(dir.clone()).await.unwrap();
        assert!(c["api_url"].is_string());
        save_launcher_config(dir.clone(), "http://x/m.json".into()).await.unwrap();
        let c = load_launcher_config(dir.clone()).await.unwrap();
        assert_eq!(c["api_url"], "http://x/m.json");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
