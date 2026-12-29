//! Estado de publicación de cada pack: con qué clave salió, si cambió desde
//! entonces y qué marca propia tiene. Se guarda junto a `server.env`, fuera del
//! pack, así que nunca se publica.

use crate::installer::packwiz_db::Catalog;
use lumineria_common::studio::Studio;
use protocol::PackPublication;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io;
use std::path::{Path, PathBuf};

const RECORD_FILE: &str = "publicacion.json";
/// Cómo estaba el pack la última vez que coincidió con lo publicado.
pub const BASE_FILE: &str = "publicado.json";
const BRAND_FILE: &str = "estudio.json";
/// Los archivos mayores se comparan por tamaño y fecha.
const MAX_HASHED: u64 = 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
pub struct Record {
    pub key: String,
    fingerprint: String,
}

impl Record {
    pub fn new(key: &str, pack_dir: &Path) -> Self {
        Self {
            key: key.to_string(),
            fingerprint: fingerprint(pack_dir),
        }
    }

    pub fn save(&self, server_dir: &Path) -> io::Result<()> {
        std::fs::write(server_dir.join(RECORD_FILE), serde_json::to_string(self)?)
    }

    pub fn read(server_dir: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(server_dir.join(RECORD_FILE)).ok()?;
        serde_json::from_str(&text).ok()
    }
}

/// Olvida la publicación `key` tras retirarla.
pub fn forget(server_dir: &Path, key: &str) {
    if Record::read(server_dir).is_none_or(|r| r.key == key) {
        let _ = std::fs::remove_file(server_dir.join(RECORD_FILE));
        let _ = std::fs::remove_file(server_dir.join(BASE_FILE));
    }
}

/// Un pack publicado antes de llevar este registro se busca por su id y se da
/// por pendiente: no hay con qué compararlo.
pub fn describe(server_dir: &Path, id: &str, catalog: &Catalog) -> Option<PackPublication> {
    let record = Record::read(server_dir);
    let key = record.as_ref().map_or(id, |r| r.key.as_str());
    let entry = catalog.get(key)?;
    Some(PackPublication {
        key: key.to_string(),
        featured: entry.featured,
        pending: record
            .as_ref()
            .is_none_or(|r| r.fingerprint != fingerprint(&server_dir.join("packwiz"))),
    })
}

pub fn read_brand(server_dir: &Path) -> Option<Studio> {
    let text = std::fs::read_to_string(server_dir.join(BRAND_FILE)).ok()?;
    serde_json::from_str::<Studio>(&text).ok()?.sanitized()
}

/// Guarda la marca del pack; `None` la quita.
pub fn save_brand(server_dir: &Path, brand: Option<&Studio>) -> io::Result<()> {
    let path = server_dir.join(BRAND_FILE);
    match brand {
        Some(brand) => std::fs::write(path, serde_json::to_string_pretty(brand)?),
        None => match std::fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    }
}

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => files(&entry.path(), out),
            Ok(kind) if kind.is_file() => out.push(entry.path()),
            _ => {}
        }
    }
}

/// Huella del contenido del pack. Ignora lo que `packwiz refresh` regenera. De los
/// JAR basta el tamaño: su hash ya está en el `.pw.toml`.
fn fingerprint(pack_dir: &Path) -> String {
    let mut paths = Vec::new();
    files(pack_dir, &mut paths);
    paths.sort();
    let mut hash = Sha256::new();
    for path in paths {
        let name = path.strip_prefix(pack_dir).unwrap_or(&path);
        if name == Path::new("index.toml") {
            continue;
        }
        let Ok(meta) = path.metadata() else { continue };
        hash.update(name.to_string_lossy().as_bytes());
        hash.update([0]);
        hash.update(meta.len().to_le_bytes());
        if path.extension().is_some_and(|e| e == "jar") {
            continue;
        }
        if meta.len() > MAX_HASHED {
            let modified = meta.modified().ok();
            let age = modified.and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok());
            hash.update(age.unwrap_or_default().as_nanos().to_le_bytes());
            continue;
        }
        let Ok(data) = std::fs::read(&path) else {
            continue;
        };
        if name == Path::new("pack.toml") {
            // El hash del índice cambia con cada `refresh`.
            for line in String::from_utf8_lossy(&data).lines() {
                if !line.trim_start().starts_with("hash =") {
                    hash.update(line.as_bytes());
                }
            }
        } else {
            hash.update(Sha256::digest(&data));
        }
    }
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog(key: &str) -> Catalog {
        serde_json::from_value(serde_json::json!({ key: {
            "title": "T", "mc_version": "1.21.1", "version_id": "v", "java_version": 21,
            "loader_name": "Fabric", "loader_url": "", "packwiz_url": "p", "image": "", "featured": true
        }}))
        .unwrap()
    }

    #[test]
    fn detecta_cambios_desde_la_ultima_publicacion() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let pack = dir.join("packwiz");
        std::fs::create_dir_all(pack.join("mods")).unwrap();
        std::fs::write(pack.join("pack.toml"), "name = \"p\"\nhash = \"1\"\n").unwrap();
        let listado = catalog("evento");
        assert!(describe(dir, "otro", &listado).is_none());
        assert!(describe(dir, "evento", &listado).unwrap().pending);

        Record::new("evento", &pack).save(dir).unwrap();
        let estado = describe(dir, "otro-id", &listado).unwrap();
        assert!(estado.key == "evento" && estado.featured && !estado.pending);

        // Regenerar el índice no es un cambio; añadir un mod, sí.
        std::fs::write(pack.join("pack.toml"), "name = \"p\"\nhash = \"2\"\n").unwrap();
        std::fs::write(pack.join("index.toml"), "x").unwrap();
        assert!(!describe(dir, "evento", &listado).unwrap().pending);
        std::fs::write(pack.join("mods/a.pw.toml"), "x").unwrap();
        assert!(describe(dir, "evento", &listado).unwrap().pending);

        forget(dir, "ajeno");
        assert!(Record::read(dir).is_some());
        forget(dir, "evento");
        assert!(Record::read(dir).is_none());
    }

    #[test]
    fn la_marca_del_pack_se_guarda_y_se_quita() {
        let dir = tempfile::tempdir().unwrap();
        let marca = Studio {
            name: "Kondra".into(),
            ..Studio::default()
        };
        save_brand(dir.path(), Some(&marca)).unwrap();
        assert_eq!(read_brand(dir.path()), Some(marca));
        save_brand(dir.path(), None).unwrap();
        save_brand(dir.path(), None).unwrap();
        assert!(read_brand(dir.path()).is_none());
    }
}
