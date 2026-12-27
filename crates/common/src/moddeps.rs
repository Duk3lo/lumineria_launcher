//! Qué ids aporta y cuáles exige cada `.jar` de mod, y qué falta en un conjunto de jars.
//! Los jars son datos no fiables: todo lo que se lee de ellos tiene tope.

use crate::modinfo::FABRIC_DEFAULT;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read, Seek};

/// Ids que ya trae el loader o el juego: no se instalan.
const BUILT_IN: &[&str] = &[
    "minecraft",
    "fabricloader",
    "fabric-loader",
    "java",
    "quilt_loader",
    "forge",
    "neoforge",
    "fml",
    "javafml",
    "mixinextras",
];

/// Ids cuyo slug en Modrinth no es el propio id.
const ALIASES: &[(&str, &str)] = &[
    ("architectury", "architectury-api"),
    ("cloth-config2", "cloth-config"),
    ("yet_another_config_lib_v3", "yacl"),
    ("yet_another_config_lib", "yacl"),
    ("kotlinforforge", "kotlin-for-forge"),
    ("fabric-language-kotlin", "fabric-language-kotlin"),
    ("forgeconfigapiport", "forge-config-api-port"),
    ("puzzleslib", "puzzles-lib"),
];

const MAX_DESCRIPTOR_BYTES: u64 = 1024 * 1024;
const MAX_NESTED_BYTES: u64 = 64 * 1024 * 1024;
const MAX_NESTED_DEPTH: usize = 3;
/// Jars embebidos que se abren como mucho por cada mod (Fabric API trae unas decenas).
const MAX_NESTED_JARS: usize = 200;
const MAX_ID_LEN: usize = 64;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct JarInfo {
    pub provides: BTreeSet<String>,
    pub requires: BTreeSet<String>,
}

/// El id sale de un jar y acaba en una URL: solo se admite el alfabeto de los ids de mod.
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Slug de Modrinth que corresponde a un id de mod, o `None` si lo da el loader o no es válido.
pub fn modrinth_slug(mod_id: &str) -> Option<String> {
    if !valid_id(mod_id) || BUILT_IN.contains(&mod_id) {
        return None;
    }
    if let Some((_, slug)) = ALIASES.iter().find(|(id, _)| *id == mod_id) {
        return Some((*slug).to_string());
    }
    // `fabric`, `fabric-resource-loader-v0`, `fabric_api_base`…: todo viene en Fabric API.
    if mod_id == "fabric" || mod_id.starts_with("fabric-") || mod_id.starts_with("fabric_") {
        return Some(FABRIC_DEFAULT.to_string());
    }
    Some(mod_id.replace('_', "-"))
}

fn read_limited<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    name: &str,
    limit: u64,
) -> Option<Vec<u8>> {
    let entry = archive.by_name(name).ok()?;
    let mut bytes = Vec::new();
    entry.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

pub(crate) fn read_text<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    name: &str,
) -> Option<String> {
    String::from_utf8(read_limited(archive, name, MAX_DESCRIPTOR_BYTES)?).ok()
}

/// Cadena suelta u objeto `{"id": …}`; Quilt admite el prefijo `grupo:`.
fn json_id(value: &serde_json::Value) -> Option<&str> {
    let id = value.as_str().or_else(|| value["id"].as_str())?;
    Some(id.rsplit(':').next().unwrap_or(id))
}

fn json_ids(value: &serde_json::Value) -> impl Iterator<Item = String> + '_ {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| json_id(v).map(str::to_string))
}

fn fabric_info(text: &str, client_only: bool, info: &mut JarInfo) {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(text) else {
        return;
    };
    info.provides
        .extend(json["id"].as_str().map(str::to_string));
    info.provides.extend(json_ids(&json["provides"]));
    if client_only && json["environment"].as_str() == Some("server") {
        return;
    }
    if let Some(deps) = json["depends"].as_object() {
        info.requires.extend(deps.keys().cloned());
    }
}

fn quilt_info(text: &str, info: &mut JarInfo) {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(text) else {
        return;
    };
    let quilt = &json["quilt_loader"];
    info.provides
        .extend(quilt["id"].as_str().map(str::to_string));
    info.provides.extend(json_ids(&quilt["provides"]));
    for dep in quilt["depends"].as_array().into_iter().flatten() {
        if dep["optional"].as_bool() != Some(true) {
            info.requires.extend(json_id(dep).map(str::to_string));
        }
    }
}

/// `mods.toml` de NeoForge/Forge: de `[[dependencies.<modid>]]` solo las obligatorias.
/// NeoForge usa `type = "required"` (el valor por defecto) y Forge `mandatory = true`.
fn forge_info(text: &str, client_only: bool, info: &mut JarInfo) {
    let Ok(doc) = text.parse::<toml::Table>() else {
        return;
    };
    let mods = doc.get("mods").and_then(|m| m.as_array());
    for entry in mods.into_iter().flatten() {
        if let Some(id) = entry.get("modId").and_then(|m| m.as_str()) {
            info.provides.insert(id.to_string());
        }
    }
    let Some(by_mod) = doc.get("dependencies").and_then(|d| d.as_table()) else {
        return;
    };
    let required = by_mod
        .values()
        .filter_map(|v| v.as_array())
        .flatten()
        .filter_map(|dep| dep.as_table())
        .filter(|dep| {
            let required_type = dep
                .get("type")
                .and_then(|t| t.as_str())
                .map(|t| t.eq_ignore_ascii_case("required"));
            let mandatory = dep.get("mandatory").and_then(|m| m.as_bool());
            let server_side = dep
                .get("side")
                .and_then(|s| s.as_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("server"));
            required_type.or(mandatory).unwrap_or(true) && !(client_only && server_side)
        })
        .filter_map(|dep| dep.get("modId").and_then(|m| m.as_str()));
    info.requires.extend(required.map(str::to_string));
}

/// Lee el descriptor que usaría `loader` (slug de Modrinth). Con `None` (el agente, al armar
/// el pack) vale el primero que haya y no se descarta nada por lado.
fn read_descriptor<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
    loader: Option<&str>,
    info: &mut JarInfo,
) {
    let client = loader.is_some();
    let wanted: &[&str] = match loader {
        Some("fabric") => &["fabric.mod.json"],
        Some("quilt") => &["quilt.mod.json", "fabric.mod.json"],
        Some("forge") => &["META-INF/mods.toml"],
        Some("neoforge") => &["META-INF/neoforge.mods.toml", "META-INF/mods.toml"],
        _ => &[
            "fabric.mod.json",
            "META-INF/neoforge.mods.toml",
            "META-INF/mods.toml",
        ],
    };
    for name in wanted {
        let Some(text) = read_text(archive, name) else {
            continue;
        };
        match *name {
            "fabric.mod.json" => fabric_info(&text, client, info),
            "quilt.mod.json" => quilt_info(&text, info),
            _ => forge_info(&text, client, info),
        }
        return;
    }
}

fn inspect_into<R: Read + Seek>(
    reader: R,
    loader: Option<&str>,
    depth: usize,
    budget: &mut usize,
    info: &mut JarInfo,
) -> bool {
    let Ok(mut archive) = zip::ZipArchive::new(reader) else {
        return false;
    };
    read_descriptor(&mut archive, loader, info);
    if depth >= MAX_NESTED_DEPTH {
        return true;
    }
    // Jar-in-Jar: las librerías que el mod ya trae dentro no faltan.
    let nested: Vec<String> = archive
        .file_names()
        .filter_map(Result::ok)
        .filter(|n| {
            (n.starts_with("META-INF/jars/") || n.starts_with("META-INF/jarjar/"))
                && n.ends_with(".jar")
        })
        .map(|n| n.into_owned())
        .collect();
    for name in nested {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        if let Some(bytes) = read_limited(&mut archive, &name, MAX_NESTED_BYTES) {
            inspect_into(Cursor::new(bytes), loader, depth + 1, budget, info);
        }
    }
    true
}

/// Ids que aporta y exige un jar (contando los embebidos), o `None` si no es un zip.
pub fn inspect_jar<R: Read + Seek>(reader: R, loader: Option<&str>) -> Option<JarInfo> {
    let mut info = JarInfo::default();
    let mut budget = MAX_NESTED_JARS;
    inspect_into(reader, loader, 0, &mut budget, &mut info).then_some(info)
}

/// Dependencias obligatorias de un mod (Fabric, NeoForge o Forge), como slugs de Modrinth.
pub fn jar_dependencies(jar: &[u8]) -> Vec<String> {
    let Some(info) = inspect_jar(Cursor::new(jar), None) else {
        return Vec::new();
    };
    info.requires
        .difference(&info.provides)
        .filter_map(|id| modrinth_slug(id))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Lo que ningún jar aporta: slug de Modrinth → ids que se esperan de él.
pub fn missing_dependencies(jars: &[JarInfo]) -> BTreeMap<String, BTreeSet<String>> {
    let provided: BTreeSet<&String> = jars.iter().flat_map(|j| &j.provides).collect();
    let mut missing: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for id in jars.iter().flat_map(|j| &j.requires) {
        if provided.contains(id) {
            continue;
        }
        if let Some(slug) = modrinth_slug(id) {
            missing.entry(slug).or_default().insert(id.clone());
        }
    }
    missing
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn jar(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in entries {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(content).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn info(bytes: &[u8], loader: &str) -> JarInfo {
        inspect_jar(Cursor::new(bytes), Some(loader)).unwrap()
    }

    #[test]
    fn lo_embebido_y_lo_ya_instalado_no_falta() {
        let lib = jar(&[("fabric.mod.json", br#"{"id":"embebida"}"#)]);
        let main = jar(&[
            (
                "fabric.mod.json",
                br#"{"id":"a","depends":{"embebida":"*","b":"*","geckolib":"*","fabricloader":"*"}}"#,
            ),
            ("META-INF/jars/lib.jar", &lib),
        ]);
        let other = jar(&[("fabric.mod.json", br#"{"id":"x","provides":["b"]}"#)]);
        let missing = missing_dependencies(&[info(&main, "fabric"), info(&other, "fabric")]);
        assert_eq!(missing.keys().collect::<Vec<_>>(), ["geckolib"]);
    }

    #[test]
    fn cada_loader_lee_su_descriptor() {
        let multi = jar(&[
            ("fabric.mod.json", br#"{"id":"a","depends":{"fabric":"*"}}"#),
            (
                "META-INF/neoforge.mods.toml",
                b"[[mods]]\nmodId='a'\n[[dependencies.a]]\nmodId='curios'\n[[dependencies.a]]\nmodId='solo'\nside='SERVER'\n",
            ),
        ]);
        let neo = info(&multi, "neoforge");
        assert_eq!(neo.requires.iter().collect::<Vec<_>>(), ["curios"]);
        assert!(neo.provides.contains("a"));
        assert!(info(&multi, "fabric").requires.contains("fabric"));
        assert_eq!(info(&multi, "forge"), JarInfo::default());
    }

    #[test]
    fn quilt_ignora_las_opcionales_y_el_grupo() {
        let q = jar(&[(
            "quilt.mod.json",
            br#"{"quilt_loader":{"id":"a","depends":["org.x:uno",{"id":"dos"},{"id":"tres","optional":true}]}}"#,
        )]);
        assert_eq!(
            info(&q, "quilt").requires.iter().collect::<Vec<_>>(),
            ["dos", "uno"]
        );
    }

    #[test]
    fn ids_raros_no_llegan_a_la_url_y_los_alias_se_aplican() {
        for bad in ["", "../x", "a/b", "a?b", &"a".repeat(65)] {
            assert_eq!(modrinth_slug(bad), None, "{bad}");
        }
        assert_eq!(
            modrinth_slug("architectury").as_deref(),
            Some("architectury-api")
        );
        assert_eq!(
            modrinth_slug("fabric-language-kotlin").as_deref(),
            Some("fabric-language-kotlin")
        );
    }

    #[test]
    fn un_descriptor_gigante_se_ignora() {
        let huge = vec![b' '; (MAX_DESCRIPTOR_BYTES + 1) as usize];
        let bytes = jar(&[("fabric.mod.json", &huge)]);
        assert_eq!(info(&bytes, "fabric"), JarInfo::default());
    }
}
