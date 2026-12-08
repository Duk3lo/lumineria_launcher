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

/// Loaders de plugins que admite cada tipo de servidor (vacío si no usa plugins).
/// Folia solo carga los que declaran soportarlo.
pub fn plugin_loaders(server_type: &str) -> &'static [&'static str] {
    match server_type.to_ascii_lowercase().as_str() {
        "paper" | "spigot" => &["paper", "spigot", "bukkit"],
        "folia" => &["folia"],
        "velocity" => &["velocity"],
        _ => &[],
    }
}

/// Facetas de «Descubrir»: `None` si ese tipo de contenido no vale para el servidor.
pub fn content_facets(kind: &str, server_type: &str, mc_version: &str) -> Option<String> {
    let version = vec![format!("versions:{mc_version}")];
    let project = |t: &str| vec![format!("project_type:{t}")];
    let category = |c: &str| format!("categories:{c}");
    let loader = loader_slug(server_type);
    let plugins = plugin_loaders(server_type);
    let list = match kind {
        "mods" => return loader.map(|l| facets(mc_version, l)),
        "modpacks" => vec![project("modpack"), version, vec![category(loader?)]],
        "shaders" => {
            loader?;
            // Iris y Oculus cargan los formatos de Iris y OptiFine.
            let formats = vec![category("iris"), category("optifine")];
            vec![project("shader"), version, formats]
        }
        "resourcepacks" => {
            loader?;
            vec![project("resourcepack"), version]
        }
        "plugins" if !plugins.is_empty() => {
            let mut list = vec![plugins.iter().map(|l| category(l)).collect()];
            // La versión de un servidor Velocity es la del proxy, no la de Minecraft.
            if !server_type.eq_ignore_ascii_case("velocity") {
                list.push(version);
            }
            list
        }
        "datapacks" if plugins.contains(&"paper") || plugins.contains(&"folia") => {
            vec![project("datapack"), version]
        }
        _ => return None,
    };
    Some(serde_json::json!(list).to_string())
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

/// Busca modpacks (cualquier versión y loader). Con `query` vacío, los más descargados.
pub async fn search_modpacks(
    client: &reqwest::Client,
    query: &str,
    offset: u32,
    limit: u32,
) -> Result<SearchPage, String> {
    let facets = serde_json::json!([["project_type:modpack"]]).to_string();
    run_search(client, query, &facets, "downloads", offset, limit).await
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
    let facets = facets(mc_version, loader);
    run_search(client, query, &facets, sort, offset, limit).await
}

/// Busca con facetas ya montadas (ver [`content_facets`]).
pub async fn run_search(
    client: &reqwest::Client,
    query: &str,
    facets: &str,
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
            ("facets", facets),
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
    #[serde(default)]
    pub sha512: String,
    pub primary: bool,
}

/// La versión más reciente compatible de un proyecto, lista para descargar.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ResolvedVersion {
    pub project_id: String,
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
        project_id: text(v, "project_id"),
        version_id: v["id"].as_str()?.to_string(),
        version_number: text(v, "version_number"),
        file: VersionFile {
            url: pick["url"].as_str()?.to_string(),
            filename: pick["filename"].as_str()?.to_string(),
            sha1: pick["hashes"]["sha1"].as_str()?.to_string(),
            sha512: text(&pick["hashes"], "sha512"),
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

/// Archivo `.mrpack` de la última versión estable de un modpack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModpackFile {
    pub project_id: String,
    pub version_id: String,
    pub version_number: String,
    pub url: String,
    pub sha1: String,
    pub sha512: String,
}

fn pick_modpack_file(versions: &[serde_json::Value]) -> Option<ModpackFile> {
    // Modrinth las devuelve de la más nueva a la más antigua.
    let version = versions
        .iter()
        .find(|v| v["version_type"].as_str() == Some("release"))?;
    let is_pack = |f: &&serde_json::Value| {
        f["filename"]
            .as_str()
            .is_some_and(|n| n.ends_with(".mrpack"))
    };
    let files = version["files"].as_array()?;
    let file = files
        .iter()
        .filter(is_pack)
        .find(|f| f["primary"].as_bool() == Some(true))
        .or_else(|| files.iter().find(is_pack))?;
    Some(ModpackFile {
        project_id: text(version, "project_id"),
        version_id: text(version, "id"),
        version_number: text(version, "version_number"),
        url: file["url"].as_str()?.to_string(),
        sha1: file["hashes"]["sha1"].as_str()?.to_string(),
        sha512: file["hashes"]["sha512"].as_str()?.to_string(),
    })
}

async fn get_json<T: serde::de::DeserializeOwned>(
    client: &reqwest::Client,
    path: &str,
    query: &[(&str, String)],
) -> Result<T, String> {
    client
        .get(format!("{API}/{path}"))
        .header("User-Agent", USER_AGENT)
        .timeout(std::time::Duration::from_secs(20))
        .query(query)
        .send()
        .await
        .map_err(|e| format!("Sin conexión con Modrinth: {e}"))?
        .error_for_status()
        .map_err(|e| format!("Modrinth respondió con error: {e}"))?
        .json()
        .await
        .map_err(|e| format!("Respuesta de Modrinth inválida: {e}"))
}

/// Última versión estable del modpack `project`, o `None` si no tiene ninguna.
/// Con `target = (minecraft, loader)` solo cuentan las compatibles.
/// `project` debe venir ya validado: forma parte de la URL.
pub async fn resolve_modpack(
    client: &reqwest::Client,
    project: &str,
    target: Option<(&str, &str)>,
) -> Result<Option<ModpackFile>, String> {
    let query = target.map_or_else(Vec::new, |(mc, loader)| {
        vec![
            ("game_versions", serde_json::json!([mc]).to_string()),
            ("loaders", serde_json::json!([loader]).to_string()),
        ]
    });
    let versions: Vec<serde_json::Value> =
        get_json(client, &format!("project/{project}/version"), &query).await?;
    Ok(pick_modpack_file(&versions))
}

/// El `.mrpack` de una versión concreta (`version_id` ya validado).
pub async fn modpack_version(
    client: &reqwest::Client,
    version_id: &str,
) -> Result<Option<ModpackFile>, String> {
    let version: serde_json::Value =
        get_json(client, &format!("version/{version_id}"), &[]).await?;
    Ok(pick_modpack_file(std::slice::from_ref(&version)))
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
    fn el_modpack_sale_de_la_ultima_version_estable() {
        let file = |n: &str| {
            serde_json::json!({"url": n, "filename": n, "primary": true,
                "hashes": {"sha1": "a", "sha512": "b"}})
        };
        let versions = [
            serde_json::json!({"version_type": "beta", "files": [file("beta.mrpack")]}),
            serde_json::json!({"version_type": "release", "files": [file("estable.mrpack")]}),
        ];
        assert_eq!(pick_modpack_file(&versions).unwrap().url, "estable.mrpack");
        assert_eq!(pick_modpack_file(&versions[..1]), None);
    }

    #[test]
    fn loaders_y_orden() {
        assert_eq!(loader_slug("NeoForge"), Some("neoforge"));
        assert_eq!(loader_slug("Vanilla"), None);
        assert_eq!(sort_index("follows"), "follows");
        assert_eq!(sort_index("cualquier cosa"), "downloads");
    }

    #[test]
    fn cada_servidor_tiene_sus_categorias() {
        let ok = |kind, server| content_facets(kind, server, "1.21.1").is_some();
        for kind in ["mods", "modpacks", "shaders", "resourcepacks"] {
            assert!(ok(kind, "fabric"), "{kind}");
            assert!(!ok(kind, "paper"), "{kind}");
        }
        assert!(ok("plugins", "paper") && ok("datapacks", "folia"));
        assert!(ok("plugins", "velocity") && !ok("datapacks", "velocity"));
        assert!(!ok("plugins", "forge"));
        assert_eq!(plugin_loaders("folia"), ["folia"]);
        assert!(plugin_loaders("Paper").contains(&"bukkit"));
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

    #[tokio::test]
    #[ignore = "usa la red"]
    async fn modrinth_real_modpacks() {
        let client = reqwest::Client::new();
        let page = search_modpacks(&client, "", 0, 3).await.unwrap();
        let pack = resolve_modpack(&client, &page.hits[0].project_id, None)
            .await
            .unwrap()
            .unwrap();
        assert!(is_trusted_download(&pack.url));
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
