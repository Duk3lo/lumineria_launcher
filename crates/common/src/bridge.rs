use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Disabled,
    Optional,
    Required,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bridge {
    pub mode: Mode,
    pub sha256: String,
}

pub const LIMIT: usize = 16 * 1024 * 1024;
pub fn filename(mc: &str, loader: &str) -> Result<String> {
    let loader = loader.to_ascii_lowercase();
    ensure!(
        matches!(
            (mc, loader.as_str()),
            ("1.20.1", "fabric" | "forge") | ("1.21.1", "fabric" | "neoforge")
        ),
        "No hay puente para {loader} {mc}"
    );
    Ok(format!("lumineriabase-{loader}-{mc}.jar"))
}

pub fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn validate(bytes: &[u8], mc: &str, loader: &str) -> Result<String> {
    filename(mc, loader)?;
    ensure!(bytes.len() <= LIMIT, "Puente demasiado grande");
    let mut jar = zip::ZipArchive::new(Cursor::new(bytes))?;
    ensure!(
        jar.file_names()
            .any(|n| n.is_ok_and(|s| s.ends_with("/PresenceReporter.class"))),
        "Faltan clases del puente"
    );
    let path = match loader.to_ascii_lowercase().as_str() {
        "fabric" => "fabric.mod.json",
        "forge" => "META-INF/mods.toml",
        _ => "META-INF/neoforge.mods.toml",
    };
    let mut raw = String::new();
    jar.by_name(path)?.take(65537).read_to_string(&mut raw)?;
    ensure!(raw.len() <= 65536, "Descriptor demasiado grande");
    let valid = if path == "fabric.mod.json" {
        let meta: serde_json::Value = serde_json::from_str(&raw)?;
        meta["id"] == "lumineriabase" && meta["depends"]["minecraft"] == format!("~{mc}")
    } else {
        let meta = serde_json::to_value(toml::from_str::<toml::Value>(&raw)?)?;
        meta["mods"][0]["modId"] == "lumineriabase"
            && meta["dependencies"]["lumineriabase"]
                .as_array()
                .is_some_and(|deps| {
                    deps.iter().any(|d| {
                        d["modId"] == "minecraft"
                            && d["versionRange"]
                                .as_str()
                                .is_some_and(|r| r.starts_with(&format!("[{mc},")))
                    })
                })
    };
    ensure!(valid, "El puente no corresponde a {loader} {mc}");
    Ok(digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn variantes() {
        assert!(filename("1.21.1", "Vanilla").is_err());
        assert!(filename("1.20.1", "NeoForge").is_err());
        assert!(filename("1.21.1", "Forge").is_err());
        assert!(validate(b"roto", "1.21.1", "Fabric").is_err());
    }
    #[test]
    #[ignore = "Requiere las cuatro compilaciones de LumineriaMod"]
    fn puentes_reales() {
        let dir = std::path::PathBuf::from(std::env::var_os("LUM_BRIDGES").unwrap());
        for (mc, loader) in [
            ("1.20.1", "Fabric"),
            ("1.20.1", "Forge"),
            ("1.21.1", "Fabric"),
            ("1.21.1", "NeoForge"),
        ] {
            let bytes = std::fs::read(dir.join(filename(mc, loader).unwrap())).unwrap();
            assert_eq!(validate(&bytes, mc, loader).unwrap(), digest(&bytes));
            assert!(validate(
                &bytes,
                mc,
                if loader == "Fabric" {
                    "Forge"
                } else {
                    "Fabric"
                }
            )
            .is_err());
        }
    }
}
