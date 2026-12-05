use crate::error::ManagerError;

#[tauri::command]
pub async fn fetch_paper_project_versions(project: String) -> Result<Vec<String>, ManagerError> {
    let client = reqwest::Client::new();
    let ua = "LumineriaManager/2.0 (contacto: admin@lumineria.local)";
    let url = format!("https://fill.papermc.io/v3/projects/{}", project);
    let response = client.get(&url).header("User-Agent", ua).send().await?;

    if !response.status().is_success() {
        return Err(ManagerError::Network(format!(
            "HTTP {} al consultar {}",
            response.status(),
            project
        )));
    }

    let json: serde_json::Value = response.json().await?;
    let versions_obj = json["versions"]
        .as_object()
        .ok_or_else(|| ManagerError::Network("Formato inesperado: falta 'versions'".to_string()))?;

    let candidates: Vec<String> = versions_obj
        .values()
        .filter_map(|v| v.as_array())
        .flatten()
        .filter_map(|v| v.as_str().map(|s| s.to_string()))
        .collect();

    let mut valid = Vec::new();
    for version in candidates {
        let builds_url = format!(
            "https://fill.papermc.io/v3/projects/{}/versions/{}/builds",
            project, version
        );
        let Ok(res) = client
            .get(&builds_url)
            .header("User-Agent", ua)
            .send()
            .await
        else {
            continue;
        };
        if !res.status().is_success() {
            continue;
        }
        let Ok(builds): Result<serde_json::Value, _> = res.json().await else {
            continue;
        };
        let has_good_build = builds
            .as_array()
            .map(|arr| {
                arr.iter().any(|b| {
                    let ch = b["channel"].as_str().unwrap_or("");
                    ch == "STABLE" || ch == "RECOMMENDED"
                })
            })
            .unwrap_or(false);
        if has_good_build {
            valid.push(version);
        }
    }

    Ok(valid)
}

#[tauri::command]
pub async fn fetch_neoforge_versions() -> Result<Vec<String>, ManagerError> {
    lumineria_common::loaders::fetch_neoforge_versions(&reqwest::Client::new())
        .await
        .map_err(ManagerError::Network)
}

#[tauri::command]
pub async fn fetch_forge_versions() -> Result<serde_json::Value, ManagerError> {
    lumineria_common::loaders::fetch_forge_versions(&reqwest::Client::new())
        .await
        .map_err(ManagerError::Network)
}
