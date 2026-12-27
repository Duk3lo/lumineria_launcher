//! Estructuras de los ficheros de packwiz (`pack.toml`, `index.toml` y `.pw.toml`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
pub struct PackToml {
    pub name: String,
    pub index: PackIndexRef,
}

#[derive(Debug, Deserialize)]
pub struct PackIndexRef {
    pub file: String,
}

#[derive(Debug, Deserialize)]
pub struct IndexToml {
    pub files: Vec<IndexFileEntry>,
}

#[derive(Debug, Deserialize)]
pub struct IndexFileEntry {
    pub file: String,
    #[serde(default)]
    pub metafile: bool,
}

/// Contenido de un `.pw.toml`.
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct ModMeta {
    pub name: String,
    pub filename: String,
    #[serde(default = "default_side")]
    pub side: String,
    /// Página que se enseña al jugador en vez de la que se deduce de la descarga.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub website: Option<String>,
    pub download: ModDownload,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct ModDownload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(
        rename = "hash-format",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub hash_format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
}

fn default_side() -> String {
    "both".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pw_toml() {
        let text = r#"
name = "Sodium"
filename = "sodium-0.5.toml.jar"
side = "client"

[download]
url = "https://cdn.modrinth.com/data/AANobbMI/sodium.jar"
hash-format = "sha512"
hash = "abc123"

[update]
[update.modrinth]
mod-id = "AANobbMI"
"#;
        let meta: ModMeta = toml::from_str(text).unwrap();
        assert_eq!(meta.name, "Sodium");
        assert_eq!(meta.side, "client");
        assert_eq!(meta.download.hash_format.as_deref(), Some("sha512"));
        assert_eq!(meta.download.hash.as_deref(), Some("abc123"));
    }

    #[test]
    fn pw_toml_without_side_or_url() {
        let meta: ModMeta = toml::from_str(
            "name = \"X\"\nfilename = \"x.jar\"\n[download]\nmode = \"metadata:curseforge\"\n",
        )
        .unwrap();
        assert_eq!(meta.side, "both");
        assert!(meta.download.url.is_none());
    }

    #[test]
    fn parses_pack_and_index() {
        let pack: PackToml =
            toml::from_str("name = \"P\"\n[index]\nfile = \"index.toml\"\n").unwrap();
        assert_eq!(pack.index.file, "index.toml");
        let index: IndexToml = toml::from_str(
            "[[files]]\nfile = \"mods/a.pw.toml\"\nmetafile = true\n[[files]]\nfile = \"config/b.json\"\n",
        )
        .unwrap();
        assert!(index.files[0].metafile);
        assert!(!index.files[1].metafile);
    }
}
