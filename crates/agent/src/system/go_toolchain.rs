//! Toolchain oficial de Go (https://go.dev/dl/) para equipos sin Go propio.

use anyhow::{bail, Context, Result};
use lumineria_common::archive;
use serde::Deserialize;
use std::path::{Path, PathBuf};

const DOWNLOAD_BASE: &str = "https://go.dev/dl/";

#[derive(Debug, Deserialize)]
struct Release {
    stable: bool,
    files: Vec<ReleaseFile>,
}

#[derive(Debug, Deserialize)]
struct ReleaseFile {
    filename: String,
    os: String,
    arch: String,
    sha256: String,
    kind: String,
}

/// Nombres que usa go.dev para el sistema y la arquitectura de este agente.
fn go_platform(os: &str, arch: &str) -> Option<(&'static str, &'static str)> {
    let os = match os {
        "linux" => "linux",
        "windows" => "windows",
        _ => return None,
    };
    let arch = match arch {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        _ => return None,
    };
    Some((os, arch))
}

/// Archivo de la primera versión estable (la más nueva) para la plataforma.
fn select_archive<'a>(releases: &'a [Release], os: &str, arch: &str) -> Option<&'a ReleaseFile> {
    releases
        .iter()
        .filter(|r| r.stable)
        .flat_map(|r| &r.files)
        .find(|f| f.kind == "archive" && f.os == os && f.arch == arch && is_safe_name(&f.filename))
}

/// El nombre viene de la red y se usa en una URL y en una ruta.
fn is_safe_name(name: &str) -> bool {
    name.starts_with("go")
        && (name.ends_with(".tar.gz") || name.ends_with(".zip"))
        && !name.contains(['/', '\\'])
}

fn go_binary(toolchain: &Path) -> PathBuf {
    toolchain
        .join("bin")
        .join(format!("go{}", std::env::consts::EXE_SUFFIX))
}

/// Devuelve el `go` de `<tools>/go`, descargándolo y verificándolo si falta.
/// `progress(descargado, total)` se llama durante la descarga.
pub(super) async fn ensure(
    client: &reqwest::Client,
    tools: &Path,
    progress: impl FnMut(u64, Option<u64>),
) -> Result<PathBuf> {
    let installed = go_binary(&tools.join("go"));
    if installed.is_file() {
        return Ok(installed);
    }
    let (os, arch) = go_platform(std::env::consts::OS, std::env::consts::ARCH)
        .context("no hay descarga de Go para este sistema o arquitectura")?;
    let releases: Vec<Release> = client
        .get(format!("{DOWNLOAD_BASE}?mode=json"))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .context("no pude consultar las versiones de Go en go.dev")?
        .json()
        .await
        .context("respuesta inesperada de go.dev")?;
    let file = select_archive(&releases, os, arch)
        .with_context(|| format!("go.dev no ofrece un archivo para {os}-{arch}"))?;

    let archive_path = tools.join(&file.filename);
    let url = format!("{DOWNLOAD_BASE}{}", file.filename);
    let result = async {
        let actual = archive::download_file(client, &url, &archive_path, progress)
            .await
            .context("no pude descargar Go")?;
        let (archive, tools, expected) = (
            archive_path.clone(),
            tools.to_path_buf(),
            file.sha256.clone(),
        );
        tokio::task::spawn_blocking(move || install_archive(&archive, &actual, &expected, &tools))
            .await?
    }
    .await;
    // El comprimido ya no hace falta, haya ido bien o mal.
    let _ = tokio::fs::remove_file(&archive_path).await;
    result
}

/// Verifica el hash y deja el toolchain en `<tools>/go`: se extrae en una
/// carpeta temporal y se renombra, así nunca queda a medias.
fn install_archive(
    archive_path: &Path,
    actual: &str,
    expected: &str,
    tools: &Path,
) -> Result<PathBuf> {
    if !actual.eq_ignore_ascii_case(expected) {
        bail!("El SHA-256 de Go no coincide (esperado {expected}, recibido {actual})");
    }
    let staging = tools.join("go.tmp");
    let dest = tools.join("go");
    for dir in [&staging, &dest] {
        if dir.exists() {
            std::fs::remove_dir_all(dir)?;
        }
    }
    archive::extract(archive_path, &staging)?;
    if !go_binary(&staging.join("go")).is_file() {
        bail!("El archivo de Go no contiene el ejecutable esperado");
    }
    std::fs::rename(staging.join("go"), &dest)?;
    std::fs::remove_dir_all(&staging)?;
    Ok(go_binary(&dest))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RELEASES: &str = r#"[
        {"version":"go1.99rc1","stable":false,"files":[
            {"filename":"go1.99rc1.linux-amd64.tar.gz","os":"linux","arch":"amd64","sha256":"rc","kind":"archive"}]},
        {"version":"go1.98.1","stable":true,"files":[
            {"filename":"go1.98.1.src.tar.gz","os":"","arch":"","sha256":"src","kind":"source"},
            {"filename":"go1.98.1.windows-amd64.msi","os":"windows","arch":"amd64","sha256":"msi","kind":"installer"},
            {"filename":"go1.98.1.windows-amd64.zip","os":"windows","arch":"amd64","sha256":"win","kind":"archive"},
            {"filename":"go1.98.1.linux-amd64.tar.gz","os":"linux","arch":"amd64","sha256":"lin","kind":"archive"},
            {"filename":"go1.98.1.linux-arm64.tar.gz","os":"linux","arch":"arm64","sha256":"arm","kind":"archive"},
            {"filename":"../go.tar.gz","os":"windows","arch":"arm64","sha256":"mal","kind":"archive"}]}
    ]"#;

    #[test]
    fn selects_the_stable_archive_of_each_platform() {
        let releases: Vec<Release> = serde_json::from_str(RELEASES).unwrap();
        for (os, arch, sha) in [
            ("linux", "x86_64", "lin"),
            ("linux", "aarch64", "arm"),
            ("windows", "x86_64", "win"),
        ] {
            let (os, arch) = go_platform(os, arch).unwrap();
            assert_eq!(select_archive(&releases, os, arch).unwrap().sha256, sha);
        }
        // Un nombre con ruta se ignora aunque venga en los metadatos.
        assert!(select_archive(&releases, "windows", "arm64").is_none());
        assert_eq!(go_platform("macos", "aarch64"), None);
        assert_eq!(go_platform("linux", "riscv64"), None);
    }

    #[test]
    fn hash_mismatch_installs_nothing() {
        let tools = tempfile::tempdir().unwrap();
        let archive = tools.path().join("go.tar.gz");
        std::fs::write(&archive, b"manipulado").unwrap();

        let error = install_archive(&archive, "aaaa", "bbbb", tools.path()).unwrap_err();

        assert!(error.to_string().contains("SHA-256"));
        assert!(!tools.path().join("go").exists());
        assert!(!tools.path().join("go.tmp").exists());
    }
}
