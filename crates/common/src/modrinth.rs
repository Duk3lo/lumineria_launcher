//! Cliente mínimo de la API de Modrinth: buscar mods (populares primero) y resolver qué
//! archivos descargar para una versión de Minecraft y un loader. Lo usa el launcher para
//! que el jugador añada mods a sus propias instancias.

use serde::{Deserialize, Serialize};

const API: &str = "https://api.modrinth.com/v2";
const USER_AGENT: &str = "Lumineria (launcher)";
const CDN_PREFIX: &str = "https://cdn.modrinth.com/";

/// Slug de Modrinth del loader, o `None` si no se pueden instalar mods (p. ej. Vanilla).
pub fn loader_slug(loader_name: &str) -> Option<&'static str> {
    match loader_name.to_ascii_lowercase().as_str() {
        "fabric" => Some("fabric"),
        "neoforge" => Some("neoforge"),
        "forge" => Some("forge"),
        "quilt" => Some("quilt"),
        _ => None,
    }
}

/// Orden de la búsqueda → valor de `index` de Modrinth. Por defecto, los más descargados.
pub fn sort_index(sort: &str) -> &'static str {
    match sort {
        "relevance" => "relevance",
        "follows" => "follows",
        "newest" => "newest",
        "updated" => "updated",
        _ => "downloads",
    }
}

/// Solo se descarga desde el CDN de Modrinth, nunca desde una URL arbitraria.
pub fn is_trusted_download(url: &str) -> bool {
    url.starts_with(CDN_PREFIX) && !url[CDN_PREFIX.len()..].contains("..")
}

/// Nombre de archivo seguro (sin rutas) y con extensión `.jar`.
pub fn safe_filename(name: &str) -> Option<String> {
    let ok = !name.is_empty()
        && name.len() <= 200
        && name.ends_with(".jar")
        && !name.contains(['/', '\\', ':', '\0'])
        && !name.starts_with('.')
        && !name.contains("..");
    ok.then(|| name.to_string())
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SearchHit {
    pub project_id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub icon_url: Option<String>,
    pub downloads: u64,
    pub follows: u64,
    pub categories: Vec<String>,
    /// `required`, `optional`, `unsupported` o `unknown`.
    pub client_side: String,
    pub server_side: String,
}

#[derive(Debug, Clone, Serialize, Default, PartialEq, Eq)]
pub struct SearchPage {
    pub hits: Vec<SearchHit>,
    pub total_hits: u64,
}

fn text(v: &serde_json::Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_string()
}

fn parse_hit(v: &serde_json::Value) -> Option<SearchHit> {
    Some(SearchHit {
        project_id: v["project_id"].as_str()?.to_string(),
        slug: v["slug"].as_str()?.to_string(),
        title: text(v, "title"),
        description: text(v, "description"),
        author: text(v, "author"),
        icon_url: v["icon_url"]
            .as_str()
            .filter(|u| !u.is_empty())
            .map(str::to_string),
        downloads: v["downloads"].as_u64().unwrap_or(0),
        follows: v["follows"].as_u64().unwrap_or(0),
        categories: v["display_categories"]
            .as_array()
            .or_else(|| v["categories"].as_array())
            .map(|c| {
                c.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        client_side: v["client_side"].as_str().unwrap_or("unknown").to_string(),
        server_side: v["server_side"].as_str().unwrap_or("unknown").to_string(),
    })
}

/// Facetas de Modrinth: mods del loader y la versión de Minecraft de la instancia.
fn facets(mc_version: &str, loader: &str) -> String {
    serde_json::json!([
        ["project_type:mod"],
        [format!("versions:{mc_version}")],
        [format!("categories:{loader}")]
    ])
    .to_string()
}

/// Busca mods compatibles. Con `query` vacío devuelve los más populares (según `sort`).
pub async fn search(
    client: &reqwest::Client,
    query: &str,
    mc_version: &str,
    loader: &str,
    sort: &str,
    offset: u32,
    limit: u32,
) -> Result<SearchPage, String> {
    let response = client
        .get(format!("{API}/search"))
        .header("User-Agent", USER_AGENT)
        .timeout(std::time::Duration::from_secs(10))
        .query(&[
            ("query", query.trim()),
            ("facets", facets(mc_version, loader).as_str()),
            ("index", sort_index(sort)),
            ("offset", offset.to_string().as_str()),
            ("limit", limit.clamp(1, 50).to_string().as_str()),
        ])
        .send()
        .await
        .map_err(|e| format!("Sin conexión con Modrinth: {e}"))?
        .error_for_status()
        .map_err(|e| format!("Modrinth respondió con error: {e}"))?;
    let body: serde_json::Value = response
        .json()
        .await
        .map_err(|e| format!("Respuesta de Modrinth inválida: {e}"))?;
    Ok(SearchPage {
        hits: body["hits"]
            .as_array()
            .map(|hits| hits.iter().filter_map(parse_hit).collect())
            .unwrap_or_default(),
        total_hits: body["total_hits"].as_u64().unwrap_or(0),
    })
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct VersionFile {
    pub url: String,
    pub filename: String,
    pub sha1: String,
    pub primary: bool,
}

/// La versión más reciente compatible de un proyecto, lista para descargar.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ResolvedVersion {
    pub version_id: String,
    pub version_number: String,
    pub file: VersionFile,
    /// Proyectos que este mod exige (`dependency_type = required`).
    pub required_projects: Vec<String>,
}

fn parse_version(v: &serde_json::Value) -> Option<ResolvedVersion> {
    let files = v["files"].as_array()?;
    let pick = files
        .iter()
        .find(|f| f["primary"].as_bool() == Some(true))
        .or_else(|| files.first())?;
    Some(ResolvedVersion {
        version_id: v["id"].as_str()?.to_string(),
        version_number: text(v, "version_number"),
        file: VersionFile {
            url: pick["url"].as_str()?.to_string(),
            filename: pick["filename"].as_str()?.to_string(),
            sha1: pick["hashes"]["sha1"].as_str()?.to_string(),
            primary: true,
        },
        required_projects: v["dependencies"]
            .as_array()
            .map(|deps| {
                deps.iter()
                    .filter(|d| d["dependency_type"].as_str() == Some("required"))
                    .filter_map(|d| d["project_id"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
    })
}

/// Versión más reciente de `project` (id o slug) para ese Minecraft y loader, o `None`.
/// Se prefieren las estables (`release`) y, si no hay, la más nueva de cualquier tipo.
pub async fn resolve_latest(
    client: &reqwest::Client,
    project: &str,
    mc_version: &str,
    loader: &str,
) -> Result<Option<ResolvedVersion>, String> {
    let response = client
        .get(format!("{API}/project/{project}/version"))
        .header("User-Agent", USER_AGENT)
        .timeout(std::time::Duration::from_secs(10))
        .query(&[
            (
                "game_versions",
                serde_json::json!([mc_version]).to_string().as_str(),
            ),
            ("loaders", serde_json::json!([loader]).to_string().as_str()),
        ])
        .send()
        .await
        .map_err(|e| format!("Sin conexión con Modrinth: {e}"))?
        .error_for_status()
        .map_err(|e| format!("Modrinth respondió con error: {e}"))?;
    let versions: Vec<serde_json::Value> = response
        .json()
        .await
        .map_err(|e| format!("Respuesta de Modrinth inválida: {e}"))?;
    // Modrinth las devuelve de la más nueva a la más antigua.
    let stable = versions
        .iter()
        .find(|v| v["version_type"].as_str() == Some("release"));
    Ok(stable.or_else(|| versions.first()).and_then(parse_version))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_se_descarga_del_cdn_de_modrinth() {
        assert!(is_trusted_download(
            "https://cdn.modrinth.com/data/x/versions/y/a.jar"
        ));
        assert!(!is_trusted_download("http://cdn.modrinth.com/a.jar"));
        assert!(!is_trusted_download(
            "https://evil.com/https://cdn.modrinth.com/a.jar"
        ));
        assert!(!is_trusted_download("https://cdn.modrinth.com/../x.jar"));
    }

    #[test]
    fn nombres_de_archivo_seguros() {
        assert_eq!(
            safe_filename("sodium-1.0.jar").as_deref(),
            Some("sodium-1.0.jar")
        );
        for bad in [
            "",
            "../a.jar",
            "a/b.jar",
            "a\\b.jar",
            ".oculto.jar",
            "a.txt",
            "C:a.jar",
        ] {
            assert_eq!(safe_filename(bad), None, "{bad}");
        }
    }

    #[test]
    fn loaders_y_orden() {
        assert_eq!(loader_slug("NeoForge"), Some("neoforge"));
        assert_eq!(loader_slug("Vanilla"), None);
        assert_eq!(sort_index("follows"), "follows");
        assert_eq!(sort_index("cualquier cosa"), "downloads");
    }

    #[test]
    fn las_facetas_filtran_por_version_y_loader() {
        let f: serde_json::Value = serde_json::from_str(&facets("1.21.1", "fabric")).unwrap();
        assert_eq!(f[1][0], "versions:1.21.1");
        assert_eq!(f[2][0], "categories:fabric");
    }

    #[test]
    fn una_version_toma_el_archivo_principal_y_las_dependencias_obligatorias() {
        let v = serde_json::json!({
            "id": "v1", "version_number": "1.0",
            "files": [
                {"url": "https://cdn.modrinth.com/a-sources.jar", "filename": "a-sources.jar", "primary": false, "hashes": {"sha1": "s"}},
                {"url": "https://cdn.modrinth.com/a.jar", "filename": "a.jar", "primary": true, "hashes": {"sha1": "h"}}
            ],
            "dependencies": [
                {"project_id": "P1", "dependency_type": "required"},
                {"project_id": "P2", "dependency_type": "optional"}
            ]
        });
        let r = parse_version(&v).unwrap();
        assert_eq!(r.file.filename, "a.jar");
        assert_eq!(r.required_projects, ["P1"]);
    }

    /// Prueba real: `cargo test -p lumineria-common -- --ignored modrinth_real --nocapture`.
    #[tokio::test]
    #[ignore = "usa la red"]
    async fn modrinth_real_populares() {
        let client = reqwest::Client::new();
        let page = search(&client, "", "1.21.1", "fabric", "downloads", 0, 5)
            .await
            .unwrap();
        for h in &page.hits {
            eprintln!("{} · {} descargas", h.title, h.downloads);
        }
        assert!(!page.hits.is_empty());
        let v = resolve_latest(&client, &page.hits[0].project_id, "1.21.1", "fabric")
            .await
            .unwrap()
            .unwrap();
        assert!(is_trusted_download(&v.file.url));
    }
}
