//! Descarga e instalación de un JRE de Adoptium en `<base_dir>/runtimes/jre-<versión>`.
//! Sin dependencias de Tauri: el progreso se notifica con un callback.

use crate::archive;
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

pub enum JavaStatus {
    Ready(PathBuf),
    Missing,
}

/// Carpeta donde se instala el JRE de la versión `version`.
pub fn runtime_dir(base_dir: &Path, version: u8) -> PathBuf {
    base_dir.join("runtimes").join(format!("jre-{version}"))
}

/// Busca un Java de la versión pedida: primero el descargado en `base_dir` y
/// luego el `java` del PATH.
pub fn check_local_java(required_version: u8, base_dir: &Path) -> JavaStatus {
    if let Some(java_path) = find_executable(&runtime_dir(base_dir, required_version)) {
        if detect_java_major_version(&java_path) == Some(required_version) {
            return JavaStatus::Ready(java_path);
        }
    }
    if detect_java_major_version(Path::new("java")) == Some(required_version) {
        return JavaStatus::Ready(PathBuf::from("java"));
    }
    JavaStatus::Missing
}

/// Devuelve un Java de la versión pedida, descargándolo si no está.
/// `progress(descargado, total)` se llama durante la descarga.
pub async fn ensure_java(
    client: &reqwest::Client,
    version: u8,
    base_dir: &Path,
    progress: impl FnMut(u64, Option<u64>),
) -> Result<PathBuf> {
    if let JavaStatus::Ready(path) = check_local_java(version, base_dir) {
        return Ok(path);
    }
    download_jre(client, version, base_dir, progress).await?;
    match check_local_java(version, base_dir) {
        JavaStatus::Ready(path) => Ok(path),
        JavaStatus::Missing => bail!("Java {version} se descargó pero no se puede ejecutar"),
    }
}

fn detect_java_major_version(java_bin: &Path) -> Option<u8> {
    let mut cmd = std::process::Command::new(java_bin);
    cmd.arg("-version");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let output = cmd.output().ok()?;
    parse_java_version(&String::from_utf8_lossy(&output.stderr))
}

/// Versión mayor a partir de la salida de `java -version` (`"1.8.0_x"` → 8, `"21.0.2"` → 21).
fn parse_java_version(stderr: &str) -> Option<u8> {
    let first_line = stderr.lines().next()?;
    let version_str = first_line.split('"').nth(1)?;
    if let Some(rest) = version_str.strip_prefix("1.") {
        rest.split('.').next()?.parse().ok()
    } else {
        version_str.split('.').next()?.parse().ok()
    }
}

fn find_executable(base_dir: &Path) -> Option<PathBuf> {
    let target_name = if cfg!(windows) { "java.exe" } else { "java" };
    for entry in std::fs::read_dir(base_dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let bin_path = path.join("bin").join(target_name);
            if bin_path.exists() {
                return Some(bin_path);
            }
        }
    }
    None
}

fn adoptium_os() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    }
}

fn adoptium_arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "aarch64",
        _ => "x64",
    }
}

fn archive_extension() -> &'static str {
    if cfg!(target_os = "windows") {
        "zip"
    } else {
        "tar.gz"
    }
}

/// Descarga y descomprime el JRE de Adoptium, sustituyendo uno previo.
pub async fn download_jre(
    client: &reqwest::Client,
    version: u8,
    base_dir: &Path,
    progress: impl FnMut(u64, Option<u64>),
) -> Result<()> {
    let url = format!(
        "https://api.adoptium.net/v3/binary/latest/{version}/ga/{}/{}/jdk/hotspot/normal/eclipse",
        adoptium_os(),
        adoptium_arch()
    );

    let runtimes_dir = base_dir.join("runtimes");
    tokio::fs::create_dir_all(&runtimes_dir).await?;

    let ext = archive_extension();
    let archive_path = runtimes_dir.join(format!("runtime_{version}.{ext}"));
    let dest_dir = runtime_dir(base_dir, version);

    if dest_dir.exists() {
        tokio::fs::remove_dir_all(&dest_dir).await.ok();
    }

    archive::download_file(client, &url, &archive_path, progress)
        .await
        .with_context(|| format!("no pude descargar Java {version} de Adoptium"))?;

    let archive = archive_path.clone();
    let dest = dest_dir.clone();
    let extracted = tokio::task::spawn_blocking(move || archive::extract(&archive, &dest)).await?;
    tokio::fs::remove_file(&archive_path).await.ok();
    extracted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_old_and_new_version_strings() {
        assert_eq!(
            parse_java_version("openjdk version \"1.8.0_402\" 2024"),
            Some(8)
        );
        assert_eq!(
            parse_java_version("openjdk version \"21.0.2\" 2024"),
            Some(21)
        );
        assert_eq!(parse_java_version("openjdk version \"25\" 2025"), Some(25));
        assert_eq!(parse_java_version("sin comillas"), None);
        assert_eq!(parse_java_version(""), None);
    }

    #[test]
    fn find_executable_looks_inside_the_extracted_folder() {
        let base = tempfile::tempdir().unwrap();
        let name = if cfg!(windows) { "java.exe" } else { "java" };
        let bin = base.path().join("jdk-21.0.2+13-jre/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join(name), b"").unwrap();
        assert_eq!(find_executable(base.path()), Some(bin.join(name)));
        assert_eq!(find_executable(&base.path().join("nada")), None);
    }
}
