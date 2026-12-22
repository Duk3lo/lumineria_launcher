//! Formato `.mrpack` de Modrinth: índice, rutas, límites, descarga verificada y lectura del zip.
//! Lo comparten el launcher (instala instancias) y el agente (importa al pack de un servidor).
//! Todo lo que trae un paquete es ajeno.

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use sha2::Sha512;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use tokio::io::AsyncWriteExt;

const MB: u64 = 1024 * 1024;
pub const MAX_PACK_BYTES: u64 = 512 * MB;
pub const MAX_INDEX_BYTES: u64 = 5 * MB;
pub const MAX_FILE_BYTES: u64 = 512 * MB;
pub const MAX_TOTAL_BYTES: u64 = 4096 * MB;
pub const MAX_OVERRIDE_BYTES: u64 = 2048 * MB;
pub const MAX_INDEX_FILES: usize = 2000;
pub const MAX_ZIP_ENTRIES: usize = 20_000;
const ALLOWED_HOSTS: [&str; 4] = [
    "cdn.modrinth.com",
    "github.com",
    "raw.githubusercontent.com",
    "gitlab.com",
];

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Index {
    format_version: u32,
    game: String,
    name: String,
    files: Vec<IndexFile>,
    dependencies: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexFile {
    pub path: String,
    pub hashes: Hashes,
    pub env: Option<Env>,
    pub downloads: Vec<String>,
    #[serde(default)]
    pub file_size: u64,
}

#[derive(Debug, Deserialize)]
pub struct Hashes {
    pub sha1: String,
    pub sha512: String,
}

#[derive(Debug, Deserialize)]
pub struct Env {
    pub client: Option<String>,
    pub server: Option<String>,
}

impl IndexFile {
    pub fn client_supported(&self) -> bool {
        self.env.as_ref().and_then(|e| e.client.as_deref()) != Some("unsupported")
    }

    pub fn server_supported(&self) -> bool {
        self.env.as_ref().and_then(|e| e.server.as_deref()) != Some("unsupported")
    }
}

/// Qué es el modpack y qué necesita para funcionar.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PackInfo {
    pub title: String,
    pub mc_version: String,
    /// `vanilla`, `fabric`, `quilt`, `forge` o `neoforge`.
    pub loader: String,
    pub loader_version: Option<String>,
}

/// Id (o slug) de proyecto o versión: acaba en URLs y en argumentos de packwiz.
pub fn is_valid_modrinth_id(id: &str) -> bool {
    id.len() <= 64
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// `(proyecto, versión)` de una descarga del CDN de Modrinth, o `None` si no lo es.
pub fn modrinth_ids(url: &str) -> Option<(&str, &str)> {
    let mut parts = url
        .strip_prefix("https://cdn.modrinth.com/data/")?
        .split('/');
    let project = parts.next()?;
    if parts.next()? != "versions" {
        return None;
    }
    let version = parts.next()?;
    parts.next()?;
    (is_valid_modrinth_id(project) && is_valid_modrinth_id(version)).then_some((project, version))
}

pub fn is_allowed_url(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https"
            && u.username().is_empty()
            && u.password().is_none()
            && u.port().is_none()
            && u.host_str().is_some_and(|h| ALLOWED_HOSTS.contains(&h))
    })
}

/// Valida una ruta relativa que viene de un archivo ajeno (índice o zip de un modpack).
/// Solo se admite `/` como separador; nada de rutas absolutas, `..`, unidades de Windows
/// ni componentes que Windows recortaría (terminados en punto o espacio).
pub fn safe_relative(path: &str) -> Result<PathBuf, String> {
    let bad = || format!("Ruta no permitida dentro del paquete: {path:?}");
    if path.is_empty()
        || path.len() > 512
        || path
            .chars()
            .any(|c| matches!(c, '\\' | ':') || c.is_control())
    {
        return Err(bad());
    }
    let mut out = PathBuf::new();
    for part in path.split('/') {
        if part.is_empty() || part.ends_with(['.', ' ']) {
            return Err(bad());
        }
        out.push(part);
    }
    Ok(out)
}

/// Valida el índice entero antes de descargar nada. Solo devuelve (y comprueba) los
/// archivos que `keep` acepta; de dónde se pueden descargar lo decide quien llama.
pub fn parse_index(
    text: &str,
    keep: impl Fn(&IndexFile) -> bool,
) -> Result<(PackInfo, Vec<IndexFile>), String> {
    let index: Index = serde_json::from_str(text).map_err(|e| format!("Índice no válido: {e}"))?;
    if index.format_version != 1 || index.game != "minecraft" {
        return Err("Formato de modpack no soportado.".into());
    }
    if index.files.len() > MAX_INDEX_FILES {
        return Err("El modpack tiene demasiados archivos.".into());
    }

    let version = |v: &String| -> Result<String, String> {
        // Acaban en rutas y URLs de los instaladores.
        let ok = !v.is_empty()
            && v.len() <= 64
            && !v.contains("..")
            && v.chars()
                .all(|c| c.is_ascii_alphanumeric() || ".-_+".contains(c));
        ok.then(|| v.clone())
            .ok_or_else(|| "El modpack declara una versión no válida.".to_string())
    };
    let mut mc_version = None;
    let mut loader = None;
    for (name, value) in &index.dependencies {
        let kind = match name.as_str() {
            "minecraft" => {
                mc_version = Some(version(value)?);
                continue;
            }
            "fabric-loader" => "fabric",
            "quilt-loader" => "quilt",
            "forge" => "forge",
            "neoforge" => "neoforge",
            other => return Err(format!("Dependencia no soportada: «{other}».")),
        };
        if loader.replace((kind, version(value)?)).is_some() {
            return Err("El modpack pide más de un loader.".into());
        }
    }
    let info = PackInfo {
        title: index.name.chars().take(80).collect(),
        mc_version: mc_version.ok_or("El modpack no indica la versión de Minecraft.")?,
        loader: loader.as_ref().map_or("vanilla", |l| l.0).to_string(),
        loader_version: loader.map(|l| l.1),
    };

    let mut seen = HashSet::new();
    let mut total = 0u64;
    let mut files = Vec::new();
    for file in index.files.into_iter().filter(|f| keep(f)) {
        safe_relative(&file.path)?;
        if !seen.insert(file.path.to_lowercase()) {
            return Err(format!("Archivo repetido: {:?}", file.path));
        }
        total = total.saturating_add(file.file_size);
        if file.file_size > MAX_FILE_BYTES || total > MAX_TOTAL_BYTES {
            return Err("El modpack pesa demasiado.".into());
        }
        files.push(file);
    }
    Ok((info, files))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Descarga `url` a `dest` sin pasar de `max` bytes y comprueba las dos firmas.
pub async fn download_verified(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    (expected_sha1, expected_sha512): (&str, &str),
    max: u64,
) -> Result<u64, String> {
    let net = |e: reqwest::Error| format!("Fallo en la descarga: {e}");
    let disk = |e: std::io::Error| format!("No se pudo guardar la descarga: {e}");
    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(net)?
        .error_for_status()
        .map_err(net)?;
    if response.url().scheme() != "https" {
        return Err("La descarga redirige a un sitio sin https.".into());
    }
    let mut file = tokio::fs::File::create(dest).await.map_err(disk)?;
    let (mut sha1, mut sha512) = (Sha1::new(), Sha512::new());
    let mut size = 0u64;
    while let Some(chunk) = response.chunk().await.map_err(net)? {
        size += chunk.len() as u64;
        if size > max {
            return Err("Una descarga pesa demasiado.".into());
        }
        sha1.update(&chunk);
        sha512.update(&chunk);
        file.write_all(&chunk).await.map_err(disk)?;
    }
    file.flush().await.map_err(disk)?;
    if !hex(&sha1.finalize()).eq_ignore_ascii_case(expected_sha1)
        || !hex(&sha512.finalize()).eq_ignore_ascii_case(expected_sha512)
    {
        return Err("Un archivo descargado no coincide con su firma.".into());
    }
    Ok(size)
}

fn zip_error(e: zip::result::ZipError) -> String {
    format!("El archivo del modpack está dañado: {e}")
}

pub fn open_pack<R: Read + Seek>(reader: R) -> Result<zip::ZipArchive<R>, String> {
    let archive = zip::ZipArchive::new(reader).map_err(zip_error)?;
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err("El modpack tiene demasiadas entradas.".into());
    }
    Ok(archive)
}

/// SKlauncher 4 usa nombres distintos para las dependencias y el tamaño de cada descarga.
fn sk_index(text: &str) -> Result<String, String> {
    use serde_json::{json, Value};
    let mut manifest: Value =
        serde_json::from_str(text).map_err(|e| format!("Índice SKpack inválido: {e}"))?;
    if manifest["formatVersion"] != 1 || manifest["game"] != "minecraft" {
        return Err("Versión de SKpack no admitida.".into());
    }
    let mc = &manifest["minecraft"];
    let mut deps = json!({"minecraft":mc["minecraftVersion"]});
    let loader = match mc["gameType"].as_str() {
        Some("vanilla") => None,
        Some("fabric") => Some("fabric-loader"),
        Some("forge") => Some("forge"),
        Some("neoforge") => Some("neoforge"),
        _ => return Err("Cargador de SKpack no admitido.".into()),
    };
    if let Some(key) = loader {
        deps[key] = mc["loaderVersion"].clone();
    }
    let files = manifest["files"]
        .as_array_mut()
        .ok_or("Falta la lista de archivos del SKpack.")?;
    for file in files {
        if file["source"] != "modrinth"
            || !file["downloads"].as_array().is_some_and(|urls| {
                urls.iter()
                    .any(|url| url.as_str().and_then(modrinth_ids).is_some())
            })
        {
            return Err(
                "El SKpack incluye una descarga que no se puede resolver desde Modrinth.".into(),
            );
        }
        if file["enabled"] == false {
            let path = file["path"].as_str().ok_or("Ruta de archivo ausente.")?;
            file["path"] = json!(format!("{path}.disabled"));
            file["env"] = json!({"client":"required","server":"unsupported"});
        } else if matches!(
            file["contentType"].as_str(),
            Some("shader" | "resourcepack")
        ) {
            file["env"] = json!({"client":"required","server":"unsupported"});
        }
        file["fileSize"] = file["size"].clone();
    }
    manifest["dependencies"] = deps;
    Ok(manifest.to_string())
}

pub fn read_index<R: Read + Seek>(archive: &mut zip::ZipArchive<R>) -> Result<String, String> {
    let sk = archive.index_for_name("modrinth.index.json").is_none();
    let name = if sk {
        "skpack.json"
    } else {
        "modrinth.index.json"
    };
    let entry = archive
        .by_name(name)
        .map_err(|_| "Falta el índice de Modrinth o SKlauncher.")?;
    let mut text = String::new();
    entry
        .take(MAX_INDEX_BYTES + 1)
        .read_to_string(&mut text)
        .map_err(|e| format!("No se pudo leer el índice: {e}"))?;
    if text.len() as u64 > MAX_INDEX_BYTES {
        return Err("El índice del modpack es demasiado grande.".into());
    }
    if sk {
        sk_index(&text)
    } else {
        Ok(text)
    }
}

/// El agente recibe el índice y las configuraciones del pack, nunca la carpeta personal del jugador.
pub fn server_pack(file: std::fs::File) -> Result<Vec<u8>, String> {
    use zip::write::SimpleFileOptions;
    if file.metadata().map_err(|e| e.to_string())?.len() > MAX_PACK_BYTES {
        return Err("El archivo supera los 512 MiB.".into());
    }
    let mut src = open_pack(file)?;
    let index = read_index(&mut src)?;
    parse_index(&index, |_| true)?;
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    out.start_file("modrinth.index.json", SimpleFileOptions::default())
        .map_err(zip_error)?;
    out.write_all(index.as_bytes()).map_err(|e| e.to_string())?;
    let mut remaining = 32 * MB;
    for prefix in ["overrides/", "server-overrides/", "client-overrides/"] {
        for_each_override(&mut src, prefix, |name, is_dir, reader| {
            if is_dir || !server_config(name) {
                return Ok(());
            }
            out.start_file(format!("{prefix}{name}"), SimpleFileOptions::default())
                .map_err(zip_error)?;
            copy_limited(reader, &mut out, &mut remaining)
        })?;
    }
    Ok(out.finish().map_err(zip_error)?.into_inner())
}

pub fn server_config(path: &str) -> bool {
    path.starts_with("config/")
        && !path.ends_with(".pw.toml")
        && path.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(
                ext,
                "toml" | "cfg" | "properties" | "json" | "json5" | "yml" | "yaml"
            )
        })
        && !path.split('/').any(|p| p.starts_with('.'))
}

/// Recorre las entradas bajo `prefix` (p. ej. `overrides/`) con su ruta relativa ya validada.
/// `visit` recibe la ruta, si es carpeta y el contenido. Los enlaces simbólicos se rechazan.
pub fn for_each_override<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    prefix: &str,
    mut visit: impl FnMut(&str, bool, &mut dyn Read) -> Result<(), String>,
) -> Result<(), String> {
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(zip_error)?;
        let name = entry.name().map_err(zip_error)?.to_string();
        let Some(rest) = name.strip_prefix(prefix).filter(|r| !r.is_empty()) else {
            continue;
        };
        if entry.is_symlink() {
            return Err("El paquete contiene enlaces simbólicos.".into());
        }
        let is_dir = entry.is_dir();
        let rest = rest.strip_suffix('/').unwrap_or(rest);
        safe_relative(rest)?;
        visit(rest, is_dir, &mut entry)?;
    }
    Ok(())
}

/// Copia descontando de `remaining` los bytes realmente descomprimidos (no los declarados).
pub fn copy_limited(
    from: &mut dyn Read,
    to: &mut dyn Write,
    remaining: &mut u64,
) -> Result<(), String> {
    let written = std::io::copy(&mut from.take(*remaining + 1), to)
        .map_err(|e| format!("No se pudo extraer un archivo: {e}"))?;
    *remaining = remaining
        .checked_sub(written)
        .ok_or("El contenido del modpack es demasiado grande.")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_de_una_descarga_de_modrinth() {
        assert_eq!(
            modrinth_ids("https://cdn.modrinth.com/data/AAAA/versions/BbBb/a.jar"),
            Some(("AAAA", "BbBb"))
        );
        for url in [
            "https://github.com/data/AAAA/versions/BbBb/a.jar",
            "https://cdn.modrinth.com/data/../versions/BbBb/a.jar",
            "https://cdn.modrinth.com/data/-x/versions/BbBb/a.jar",
            "https://cdn.modrinth.com/data/AAAA/versions/BbBb",
        ] {
            assert_eq!(modrinth_ids(url), None, "{url}");
        }
    }

    #[test]
    fn el_indice_filtra_y_valida_solo_lo_que_se_queda() {
        let text = serde_json::json!({
            "formatVersion": 1, "game": "minecraft", "name": "P",
            "dependencies": {"minecraft": "1.21.1", "quilt-loader": "1"},
            "files": [{"path": "mods/a.jar", "downloads": [], "hashes": {"sha1": "a", "sha512": "b"},
                       "env": {"client": "required", "server": "unsupported"}}]
        })
        .to_string();
        let (info, files) = parse_index(&text, IndexFile::client_supported).unwrap();
        assert_eq!((info.loader.as_str(), files.len()), ("quilt", 1));
        assert!(!files[0].server_supported());
        assert!(parse_index(&text, IndexFile::server_supported)
            .unwrap()
            .1
            .is_empty());
    }

    #[test]
    fn skpack_se_convierte_y_filtra_para_el_agente() {
        let mut src = zip::ZipWriter::new(tempfile::tempfile().unwrap());
        let index = serde_json::json!({"formatVersion":1,"game":"minecraft","name":"Demo",
            "minecraft":{"gameType":"forge","minecraftVersion":"1.20.1","loaderVersion":"47.4.32"},
            "files":[{"path":"mods/demo.jar","source":"modrinth","enabled":true,"size":42,
            "hashes":{"sha1":"a","sha512":"b"},"downloads":["https://cdn.modrinth.com/data/AAAA/versions/BBBB/demo.jar"]}]});
        let text = index.to_string();
        for (name, body) in [
            ("skpack.json", text.as_str()),
            ("overrides/config/test.toml", "a=1"),
            ("overrides/essential/personal.json", "{}"),
            ("overrides/mods/a.jar", "abc"),
        ] {
            src.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            src.write_all(body.as_bytes()).unwrap();
        }
        let bytes = server_pack(src.finish().unwrap()).unwrap();
        let mut zip = open_pack(std::io::Cursor::new(bytes)).unwrap();
        assert_eq!(zip.len(), 2);
        let (info, files) = parse_index(&read_index(&mut zip).unwrap(), |_| true).unwrap();
        assert_eq!(info.loader_version.as_deref(), Some("47.4.32"));
        assert_eq!(files[0].file_size, 42);
        assert!(sk_index(&text.replace("modrinth", "otra")).is_err());
    }
}
