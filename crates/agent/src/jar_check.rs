//! Comprobación de los `.jar` que se suben o se añaden al pack: tienen que ser
//! un mod y encajar con el loader del servidor. Los `.zip` (packs de recursos
//! y shaders) no pasan por aquí.

use crate::api::utils::EnvFile;
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::io::{Cursor, Read};
use std::path::Path;

/// Tope de lectura del MANIFEST.MF: sobra de sobra para leer `FMLModType`.
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;

/// Ficheros que identifican a un mod y el loader al que pertenecen.
const DESCRIPTORS: [(&str, Loader); 5] = [
    ("fabric.mod.json", Loader::Fabric),
    ("quilt.mod.json", Loader::Quilt),
    ("META-INF/neoforge.mods.toml", Loader::NeoForge),
    ("META-INF/mods.toml", Loader::Forge),
    ("mcmod.info", Loader::Forge),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Loader {
    Fabric,
    Quilt,
    Forge,
    NeoForge,
}

impl Loader {
    /// Loader del pack según `SERVER_TYPE`. Los tipos sin mods (paper, velocity…)
    /// devuelven `None`: ahí no hay nada que comprobar.
    fn from_server_type(server_type: &str) -> Option<Self> {
        match server_type {
            "fabric" => Some(Self::Fabric),
            "quilt" => Some(Self::Quilt),
            "forge" => Some(Self::Forge),
            "neoforge" => Some(Self::NeoForge),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Fabric => "Fabric",
            Self::Quilt => "Quilt",
            Self::Forge => "Forge",
            Self::NeoForge => "NeoForge",
        }
    }

    /// Un mod de `self` carga en un pack de `pack`. Quilt también carga mods de Fabric.
    fn loads_in(self, pack: Loader) -> bool {
        self == pack || (pack == Self::Quilt && self == Self::Fabric)
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum JarCheckError {
    #[error("'{file}' no es un .jar válido: no se pudo leer como archivo zip")]
    NotZip { file: String },
    #[error(
        "'{file}' no es un mod: no trae fabric.mod.json, quilt.mod.json, META-INF/mods.toml, META-INF/neoforge.mods.toml ni mcmod.info"
    )]
    NotAMod { file: String },
    #[error("'{file}' es un mod de {found} y el servidor usa {expected}")]
    WrongLoader {
        file: String,
        found: String,
        expected: &'static str,
    },
    #[error("'{file}' es una librería de Forge/NeoForge y el servidor usa {expected}")]
    LibraryOfOtherLoader {
        file: String,
        expected: &'static str,
    },
}

/// Lo que dice un `.jar` de sí mismo.
#[derive(Debug, PartialEq, Eq)]
struct Inspection {
    loaders: BTreeSet<Loader>,
    /// Librería de Forge/NeoForge (`FMLModType: LIBRARY` en el MANIFEST): sin descriptor de mod.
    fml_library: bool,
}

/// Loader del pack, leído de `server.env` en la carpeta del servidor.
pub async fn pack_loader(dest_dir: &Path) -> Option<Loader> {
    let content = match tokio::fs::read_to_string(dest_dir.join("server.env")).await {
        Ok(content) => content,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            tracing::warn!("no pude leer server.env de {}: {e}", dest_dir.display());
            return None;
        }
    };
    let env = EnvFile::parse(&content);
    Loader::from_server_type(env.get("SERVER_TYPE")?)
}

/// Comprueba que `bytes` es un mod y que encaja con `pack`. Sin loader de pack
/// conocido solo se exige que sea un mod.
pub fn check_mod_jar(file: &str, bytes: &[u8], pack: Option<Loader>) -> Result<(), JarCheckError> {
    let inspection = inspect(file, bytes)?;
    let Some(pack) = pack else {
        return Ok(());
    };
    if inspection.loaders.is_empty() {
        return match pack {
            Loader::Forge | Loader::NeoForge => Ok(()),
            _ => Err(JarCheckError::LibraryOfOtherLoader {
                file: file.to_string(),
                expected: pack.name(),
            }),
        };
    }
    if inspection.loaders.iter().any(|l| l.loads_in(pack)) {
        return Ok(());
    }
    let found = inspection
        .loaders
        .iter()
        .map(|l| l.name())
        .collect::<Vec<_>>()
        .join(" y ");
    Err(JarCheckError::WrongLoader {
        file: file.to_string(),
        found,
        expected: pack.name(),
    })
}

fn inspect(file: &str, bytes: &[u8]) -> Result<Inspection, JarCheckError> {
    let not_zip = || JarCheckError::NotZip {
        file: file.to_string(),
    };
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| not_zip())?;
    let names: BTreeSet<String> = archive
        .file_names()
        .map(|name| name.map(Cow::into_owned))
        .collect::<Result<_, _>>()
        .map_err(|_| not_zip())?;

    let loaders: BTreeSet<Loader> = DESCRIPTORS
        .iter()
        .filter(|(entry, _)| names.contains(*entry))
        .map(|(_, loader)| *loader)
        .collect();
    let fml_library = is_fml_library(&mut archive);

    if loaders.is_empty() && !fml_library {
        return Err(JarCheckError::NotAMod {
            file: file.to_string(),
        });
    }
    Ok(Inspection {
        loaders,
        fml_library,
    })
}

fn is_fml_library(archive: &mut zip::ZipArchive<Cursor<&[u8]>>) -> bool {
    let Ok(mut entry) = archive.by_name("META-INF/MANIFEST.MF") else {
        return false;
    };
    let mut text = String::new();
    if entry
        .by_ref()
        .take(MAX_MANIFEST_BYTES)
        .read_to_string(&mut text)
        .is_err()
    {
        return false;
    }
    text.lines()
        .filter_map(|line| line.split_once(':'))
        .any(|(key, value)| {
            key.trim().eq_ignore_ascii_case("FMLModType")
                && value.trim().eq_ignore_ascii_case("LIBRARY")
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Crea un `.jar` en memoria con las entradas dadas.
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

    const FABRIC_MOD: (&str, &[u8]) = ("fabric.mod.json", b"{}");
    const FORGE_MOD: (&str, &[u8]) = ("META-INF/mods.toml", b"modLoader=\"javafml\"");
    const NEOFORGE_MOD: (&str, &[u8]) = ("META-INF/neoforge.mods.toml", b"modLoader=\"javafml\"");
    const FML_LIBRARY: (&str, &[u8]) = (
        "META-INF/MANIFEST.MF",
        b"Manifest-Version: 1.0\r\nFMLModType: LIBRARY\r\n",
    );

    #[test]
    fn mod_of_the_pack_loader_is_accepted() {
        assert!(check_mod_jar("a.jar", &jar(&[FABRIC_MOD]), Some(Loader::Fabric)).is_ok());
        assert!(check_mod_jar("a.jar", &jar(&[FORGE_MOD]), Some(Loader::Forge)).is_ok());
        assert!(check_mod_jar("a.jar", &jar(&[NEOFORGE_MOD]), Some(Loader::NeoForge)).is_ok());
    }

    #[test]
    fn quilt_pack_accepts_fabric_mods() {
        assert!(check_mod_jar("a.jar", &jar(&[FABRIC_MOD]), Some(Loader::Quilt)).is_ok());
    }

    #[test]
    fn mod_of_another_loader_is_rejected() {
        let err = check_mod_jar("a.jar", &jar(&[FORGE_MOD]), Some(Loader::Fabric)).unwrap_err();
        assert_eq!(
            err,
            JarCheckError::WrongLoader {
                file: "a.jar".into(),
                found: "Forge".into(),
                expected: "Fabric",
            }
        );
        assert!(check_mod_jar("a.jar", &jar(&[FABRIC_MOD]), Some(Loader::NeoForge)).is_err());
    }

    #[test]
    fn forge_library_is_accepted_only_by_forge_like_packs() {
        let lib = jar(&[FML_LIBRARY]);
        assert!(check_mod_jar("lib.jar", &lib, Some(Loader::Forge)).is_ok());
        assert!(check_mod_jar("lib.jar", &lib, Some(Loader::NeoForge)).is_ok());
        assert_eq!(
            check_mod_jar("lib.jar", &lib, Some(Loader::Fabric)).unwrap_err(),
            JarCheckError::LibraryOfOtherLoader {
                file: "lib.jar".into(),
                expected: "Fabric",
            }
        );
    }

    #[test]
    fn jar_without_descriptor_is_not_a_mod() {
        let plain = jar(&[("com/example/Main.class", b"x")]);
        assert_eq!(
            check_mod_jar("x.jar", &plain, None).unwrap_err(),
            JarCheckError::NotAMod {
                file: "x.jar".into()
            }
        );
    }

    #[test]
    fn file_that_is_not_zip_is_rejected() {
        assert_eq!(
            check_mod_jar("x.jar", b"<html></html>", Some(Loader::Fabric)).unwrap_err(),
            JarCheckError::NotZip {
                file: "x.jar".into()
            }
        );
    }

    #[test]
    fn without_known_pack_loader_any_mod_is_accepted() {
        assert!(check_mod_jar("a.jar", &jar(&[FORGE_MOD]), None).is_ok());
    }

    #[test]
    fn server_types_map_to_loaders() {
        assert_eq!(Loader::from_server_type("neoforge"), Some(Loader::NeoForge));
        assert_eq!(Loader::from_server_type("paper"), None);
        assert_eq!(Loader::from_server_type(""), None);
    }
}
