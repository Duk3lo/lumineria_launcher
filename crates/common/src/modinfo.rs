//! Lectura de la información de un mod: de dónde viene, su página y sus dependencias.
//! La usan el agente (al armar el pack) y el launcher (al mostrarlo al jugador).

use std::collections::BTreeSet;

/// Ids que ya trae el loader o el juego: no se instalan.
const BUILT_IN: &[&str] = &[
    "minecraft",
    "fabricloader",
    "fabric-loader",
    "java",
    "quilt_loader",
    "forge",
    "neoforge",
];

/// Mod que todo servidor Fabric necesita y que no se suele declarar en el pack.
pub const FABRIC_DEFAULT: &str = "fabric-api";

/// Slug de Modrinth que corresponde a un id de mod de Fabric, o `None` si lo da el loader.
fn modrinth_slug(mod_id: &str) -> Option<String> {
    if BUILT_IN.contains(&mod_id) {
        return None;
    }
    // `fabric`, `fabric-resource-loader-v0`, `fabric_api_base`…: todo viene en Fabric API.
    if mod_id == "fabric" || mod_id.starts_with("fabric-") || mod_id.starts_with("fabric_") {
        return Some(FABRIC_DEFAULT.to_string());
    }
    Some(mod_id.replace('_', "-"))
}

fn read_entry(jar: &[u8], name: &str) -> Option<String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(jar)).ok()?;
    let mut entry = archive.by_name(name).ok()?;
    let mut text = String::new();
    std::io::Read::read_to_string(&mut entry, &mut text).ok()?;
    Some(text)
}

fn fabric_ids(text: &str) -> Vec<String> {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    json["depends"]
        .as_object()
        .into_iter()
        .flat_map(|deps| deps.keys().cloned())
        .collect()
}

/// `[[dependencies.<modid>]]` de NeoForge/Forge: solo las obligatorias.
/// NeoForge usa `type = "required"` (el valor por defecto) y Forge `mandatory = true`.
fn forge_ids(text: &str) -> Vec<String> {
    let Ok(doc) = text.parse::<toml::Table>() else {
        return Vec::new();
    };
    let Some(by_mod) = doc.get("dependencies").and_then(|d| d.as_table()) else {
        return Vec::new();
    };
    by_mod
        .values()
        .filter_map(|v| v.as_array())
        .flatten()
        .filter_map(|dep| dep.as_table())
        .filter(|dep| {
            let required_type = dep
                .get("type")
                .and_then(|t| t.as_str())
                .map(|t| t == "required");
            let mandatory = dep.get("mandatory").and_then(|m| m.as_bool());
            required_type.or(mandatory).unwrap_or(true)
        })
        .filter_map(|dep| {
            dep.get("modId")
                .and_then(|m| m.as_str())
                .map(str::to_string)
        })
        .collect()
}

/// Dependencias obligatorias de un mod (Fabric, NeoForge o Forge), como slugs de Modrinth.
pub fn jar_dependencies(jar: &[u8]) -> Vec<String> {
    let ids = if let Some(text) = read_entry(jar, "fabric.mod.json") {
        fabric_ids(&text)
    } else if let Some(text) = read_entry(jar, "META-INF/neoforge.mods.toml")
        .or_else(|| read_entry(jar, "META-INF/mods.toml"))
    {
        forge_ids(&text)
    } else {
        Vec::new()
    };
    ids.iter()
        .filter_map(|id| modrinth_slug(id))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Lo que se sabe de un `.pw.toml` sin salir a internet.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Source {
    pub modrinth_id: Option<String>,
    pub website: Option<String>,
}

/// `https://github.com/dueño/repo/releases/download/...` → `https://github.com/dueño/repo`.
pub fn github_repo_page(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://github.com/")?;
    let mut parts = rest.split('/');
    let (owner, repo) = (parts.next()?, parts.next()?);
    (!owner.is_empty() && !repo.is_empty()).then(|| format!("https://github.com/{owner}/{repo}"))
}

/// Origen de un mod según su `.pw.toml`: Modrinth (por id), CurseForge o un Release de GitHub.
pub fn source_of(toml_text: &str) -> Source {
    let Ok(doc) = toml_text.parse::<toml::Table>() else {
        return Source::default();
    };
    let update = doc.get("update").and_then(|u| u.as_table());
    let modrinth_id = update
        .and_then(|u| u.get("modrinth"))
        .and_then(|m| m.get("mod-id"))
        .and_then(|id| id.as_str())
        .map(str::to_string);
    if modrinth_id.is_some() {
        return Source {
            modrinth_id,
            website: None,
        };
    }
    let curseforge = update
        .and_then(|u| u.get("curseforge"))
        .and_then(|c| c.get("project-id"))
        .and_then(|id| id.as_integer());
    if let Some(project) = curseforge {
        return Source {
            modrinth_id: None,
            website: Some(format!("https://www.curseforge.com/projects/{project}")),
        };
    }
    let website = doc
        .get("download")
        .and_then(|d| d.get("url"))
        .and_then(|u| u.as_str())
        .and_then(github_repo_page);
    Source {
        modrinth_id: None,
        website,
    }
}

/// Icono y página de un proyecto de Modrinth.
#[derive(Debug, Clone)]
pub struct ModrinthInfo {
    pub icon_url: Option<String>,
    pub website: String,
}

/// Pide a Modrinth, en una sola petición, los datos de varios proyectos (por id o slug).
/// Si algo falla devuelve lo que haya (puede ser nada): la imagen siempre es opcional.
pub async fn fetch_modrinth_info(
    client: &reqwest::Client,
    ids: &[String],
) -> Vec<(String, ModrinthInfo)> {
    if ids.is_empty() {
        return Vec::new();
    }
    let wanted = serde_json::to_string(ids).unwrap_or_default();
    let Ok(response) = client
        .get("https://api.modrinth.com/v2/projects")
        .query(&[("ids", wanted.as_str())])
        .header("User-Agent", "Lumineria (modpack tools)")
        .timeout(std::time::Duration::from_secs(6))
        .send()
        .await
    else {
        return Vec::new();
    };
    let Ok(projects) = response.json::<Vec<serde_json::Value>>().await else {
        return Vec::new();
    };
    projects
        .iter()
        .filter_map(|p| {
            let (id, slug, kind) = (
                p["id"].as_str()?,
                p["slug"].as_str()?,
                p["project_type"].as_str()?,
            );
            Some((
                id.to_string(),
                ModrinthInfo {
                    icon_url: p["icon_url"].as_str().map(str::to_string),
                    website: format!("https://modrinth.com/{kind}/{slug}"),
                },
            ))
        })
        .collect()
}

/// Un mod de un pack publicado, listo para mostrarlo al jugador.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct PackMod {
    pub name: String,
    /// Nombre del `.jar` tal como queda en la carpeta `mods/` de la instancia.
    pub filename: String,
    /// `both`, `client` o `server`.
    pub side: String,
    pub icon_url: Option<String>,
    pub website: Option<String>,
    /// `mod`, `config`, `defaults`, `resourcepack`, `shader` u `other`.
    pub kind: String,
}

/// Tipo de contenido según la carpeta del pack en la que está el archivo.
pub fn kind_of(path: &str) -> &'static str {
    match path.split('/').next().unwrap_or("") {
        "mods" => "mod",
        "config" => "config",
        "lumineria-defaults" => "defaults",
        "resourcepacks" => "resourcepack",
        "shaderpacks" => "shader",
        _ => "other",
    }
}

const MAX_PACK_MODS: usize = 300;
const MAX_META_BYTES: usize = 256 * 1024;

fn sibling_url(base: &str, file: &str) -> Option<String> {
    let folder = base.rsplit_once('/')?.0;
    (!file.starts_with('/') && !file.contains("..")).then(|| format!("{folder}/{file}"))
}

async fn fetch_text(client: &reqwest::Client, url: &str) -> Option<String> {
    let response = client
        .get(url)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    if response.content_length().unwrap_or(0) as usize > MAX_META_BYTES {
        return None;
    }
    response.text().await.ok()
}

const PREVIEW_EXTENSIONS: [&str; 11] = [
    "json",
    "json5",
    "txt",
    "toml",
    "properties",
    "yml",
    "yaml",
    "cfg",
    "conf",
    "ini",
    "snbt",
];
const MAX_PREVIEW_BYTES: usize = 64 * 1024;

/// Ruta de un archivo del pack que se puede previsualizar como texto (sin `..`, sin ruta absoluta,
/// solo extensiones de configuración).
pub fn previewable_path(path: &str) -> bool {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains("..")
        && !path.contains('\\')
        && ext.is_some_and(|e| PREVIEW_EXTENSIONS.contains(&e.as_str()))
}

/// Texto de un archivo suelto del pack (configuración, valores iniciales…) para mostrarlo en una vista previa.
pub async fn fetch_pack_file_text(
    client: &reqwest::Client,
    pack_url: &str,
    path: &str,
) -> Option<String> {
    if !(pack_url.starts_with("https://") || pack_url.starts_with("http://"))
        || !previewable_path(path)
    {
        return None;
    }
    let url = sibling_url(pack_url, path)?;
    let response = client
        .get(&url)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    if response.content_length().unwrap_or(0) as usize > MAX_PREVIEW_BYTES {
        return None;
    }
    let bytes = response.bytes().await.ok()?;
    (bytes.len() <= MAX_PREVIEW_BYTES)
        .then(|| String::from_utf8(bytes.to_vec()).ok())
        .flatten()
}

/// Lee un pack de packwiz publicado (`pack.toml` → `index.toml` → cada `.pw.toml`) y devuelve
/// sus mods con nombre, lado, imagen y web. Los fallos de un mod no tumban la lista.
pub async fn fetch_pack_mods(client: &reqwest::Client, pack_url: &str) -> Vec<PackMod> {
    if !(pack_url.starts_with("https://") || pack_url.starts_with("http://")) {
        return Vec::new();
    }
    let Some(pack) = fetch_text(client, pack_url).await else {
        return Vec::new();
    };
    let Some(index_file) = pack
        .parse::<toml::Table>()
        .ok()
        .and_then(|doc| doc.get("index")?.get("file")?.as_str().map(str::to_string))
    else {
        return Vec::new();
    };
    let Some(index_url) = sibling_url(pack_url, &index_file) else {
        return Vec::new();
    };
    let Some(index) = fetch_text(client, &index_url).await else {
        return Vec::new();
    };
    let all: Vec<(String, bool)> = index
        .parse::<toml::Table>()
        .ok()
        .and_then(|doc| doc.get("files")?.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|f| {
            let path = f.get("file")?.as_str()?.to_string();
            let meta = f.get("metafile").and_then(|m| m.as_bool()) == Some(true);
            Some((path, meta))
        })
        .take(MAX_PACK_MODS)
        .collect();
    let files: Vec<String> = all
        .iter()
        .filter(|(_, m)| *m)
        .map(|(p, _)| p.clone())
        .collect();
    // Archivos sueltos del pack (configuración, valores iniciales…): no tienen ficha, se listan por nombre.
    let loose: Vec<PackMod> = all
        .iter()
        .filter(|(_, m)| !*m)
        .map(|(path, _)| {
            let kind = kind_of(path);
            PackMod {
                name: path.rsplit('/').next().unwrap_or(path).to_string(),
                filename: path.clone(),
                side: if kind == "config" { "both" } else { "client" }.to_string(),
                icon_url: None,
                website: None,
                kind: kind.to_string(),
            }
        })
        .collect();

    let index_url = index_url.as_str();
    let texts = futures_util::future::join_all(files.iter().map(|file| async move {
        let url = sibling_url(index_url, file)?;
        fetch_text(client, &url).await
    }))
    .await;

    let mut mods: Vec<(PackMod, Source)> = Vec::new();
    for (file, text) in files.iter().zip(texts) {
        let Some(text) = text else { continue };
        let Ok(doc) = text.parse::<toml::Table>() else {
            continue;
        };
        let Some(name) = doc.get("name").and_then(|n| n.as_str()) else {
            continue;
        };
        let side = doc
            .get("side")
            .and_then(|s| s.as_str())
            .unwrap_or("both")
            .to_string();
        let source = source_of(&text);
        mods.push((
            PackMod {
                name: name.to_string(),
                filename: doc
                    .get("filename")
                    .and_then(|f| f.as_str())
                    .unwrap_or_default()
                    .to_string(),
                side,
                icon_url: None,
                website: source.website.clone(),
                kind: kind_of(file).to_string(),
            },
            source,
        ));
    }

    let ids: Vec<String> = mods
        .iter()
        .filter_map(|(_, s)| s.modrinth_id.clone())
        .collect();
    let info: std::collections::HashMap<String, ModrinthInfo> = fetch_modrinth_info(client, &ids)
        .await
        .into_iter()
        .collect();
    let mut out: Vec<PackMod> = mods
        .into_iter()
        .map(|(mut m, source)| {
            if let Some(i) = source.modrinth_id.and_then(|id| info.get(&id)) {
                m.icon_url = i.icon_url.clone();
                m.website = Some(i.website.clone());
            }
            m
        })
        .collect();
    out.extend(loose);
    out.sort_by_key(|m| m.name.to_lowercase());
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn tipo_segun_la_carpeta() {
        assert_eq!(kind_of("mods/a.pw.toml"), "mod");
        assert_eq!(kind_of("config/lumineriabase/config.json"), "config");
        assert_eq!(kind_of("lumineria-defaults/options.txt"), "defaults");
        assert_eq!(kind_of("resourcepacks/x.zip"), "resourcepack");
        assert_eq!(kind_of("shaderpacks/s.zip"), "shader");
        assert_eq!(kind_of("raro.bin"), "other");
    }

    #[test]
    fn solo_se_previsualizan_rutas_seguras_de_texto() {
        assert!(previewable_path("config/lumineriabase/config.json"));
        assert!(previewable_path("lumineria-defaults/options.txt"));
        assert!(!previewable_path("../secreto.json"));
        assert!(!previewable_path("/etc/passwd.txt"));
        assert!(!previewable_path("mods/a.jar"));
        assert!(!previewable_path("sin-extension"));
    }

    use super::*;
    use std::io::Write;

    fn jar_with(json: &str) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut buf);
        zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(json.as_bytes()).unwrap();
        zip.finish().unwrap();
        buf.into_inner()
    }

    #[test]
    fn lee_las_dependencias_y_descarta_las_del_loader() {
        let jar = jar_with(
            r#"{"depends":{"fabricloader":">=0.16","minecraft":"1.21.1","java":">=21",
            "fabric-api":"*","geckolib":"*","player_animation_library":">=1.1.6"}}"#,
        );
        assert_eq!(
            jar_dependencies(&jar),
            ["fabric-api", "geckolib", "player-animation-library"]
        );
    }

    #[test]
    fn los_modulos_de_fabric_api_se_agrupan() {
        let jar = jar_with(r#"{"depends":{"fabric-resource-loader-v0":"*","fabric":"*"}}"#);
        assert_eq!(jar_dependencies(&jar), ["fabric-api"]);
    }

    fn jar_with_file(name: &str, text: &str) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut buf);
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(text.as_bytes()).unwrap();
        zip.finish().unwrap();
        buf.into_inner()
    }

    #[test]
    fn neoforge_lee_solo_las_obligatorias() {
        let jar = jar_with_file(
            "META-INF/neoforge.mods.toml",
            r#"
[[dependencies.mimod]]
modId = "neoforge"
type = "required"
[[dependencies.mimod]]
modId = "geckolib"
type = "required"
[[dependencies.mimod]]
modId = "curios"
[[dependencies.mimod]]
modId = "jei"
type = "optional"
"#,
        );
        assert_eq!(jar_dependencies(&jar), ["curios", "geckolib"]);
    }

    #[test]
    fn forge_usa_mandatory() {
        let jar = jar_with_file(
            "META-INF/mods.toml",
            r#"
[[dependencies.mimod]]
modId = "forge"
mandatory = true
[[dependencies.mimod]]
modId = "architectury"
mandatory = true
[[dependencies.mimod]]
modId = "jei"
mandatory = false
"#,
        );
        assert_eq!(jar_dependencies(&jar), ["architectury"]);
    }

    #[test]
    fn un_jar_sin_fabric_mod_json_no_da_dependencias() {
        assert!(jar_dependencies(b"no es un zip").is_empty());
    }

    #[test]
    fn modrinth_se_reconoce_por_su_id() {
        let toml = "name='x'\n[update.modrinth]\nmod-id='P7dR8mSH'\nversion='abc'\n";
        assert_eq!(source_of(toml).modrinth_id.as_deref(), Some("P7dR8mSH"));
    }

    #[test]
    fn curseforge_enlaza_a_su_pagina() {
        let toml = "name='x'\n[update.curseforge]\nfile-id=1\nproject-id=306612\n";
        assert_eq!(
            source_of(toml).website.as_deref(),
            Some("https://www.curseforge.com/projects/306612")
        );
    }

    #[test]
    fn un_release_de_github_enlaza_a_su_repositorio() {
        let toml = "name='x'\n[download]\nurl='https://github.com/Duk3lo/lumineria-packs/releases/download/v1/a.jar'\n";
        assert_eq!(
            source_of(toml).website.as_deref(),
            Some("https://github.com/Duk3lo/lumineria-packs")
        );
    }

    /// Prueba real: `cargo test -p lumineria-common -- --ignored pack_real --nocapture`.
    #[tokio::test]
    #[ignore = "usa la red"]
    async fn pack_real_publicado() {
        let client = reqwest::Client::new();
        let mods = fetch_pack_mods(
            &client,
            "https://duk3lo.github.io/lumineria-packs/kondra-creations/pack.toml",
        )
        .await;
        for m in &mods {
            eprintln!("{m:?}");
        }
        assert!(mods
            .iter()
            .any(|m| m.name.to_lowercase().contains("geckolib")));
    }

    #[test]
    fn las_rutas_del_pack_cuelgan_de_su_carpeta() {
        assert_eq!(
            sibling_url("https://a.io/p/kondra/pack.toml", "index.toml").as_deref(),
            Some("https://a.io/p/kondra/index.toml")
        );
        assert_eq!(
            sibling_url("https://a.io/p/kondra/index.toml", "mods/x.pw.toml").as_deref(),
            Some("https://a.io/p/kondra/mods/x.pw.toml")
        );
        assert_eq!(sibling_url("https://a.io/p/pack.toml", "../x"), None);
    }

    #[test]
    fn un_enlace_cualquiera_no_inventa_pagina() {
        let toml = "name='x'\n[download]\nurl='https://ejemplo.org/a.jar'\n";
        assert_eq!(source_of(toml), Source::default());
    }
}
