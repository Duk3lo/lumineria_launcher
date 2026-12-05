//! Descarga de archivos grandes (con su SHA-256) y extracción de `zip` y
//! `tar.gz` sin que ninguna entrada pueda salirse del destino.

use anyhow::{bail, Context, Result};
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::path::{Component, Path};
use tokio::io::AsyncWriteExt;

/// Descarga `url` en `dest` y devuelve el SHA-256 (hex) de lo recibido.
/// `progress(descargado, total)` se llama durante la descarga.
pub async fn download_file(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<String> {
    let response = client.get(url).send().await?;
    if !response.status().is_success() {
        bail!("El servidor respondió {}. URL: {url}", response.status());
    }
    let total = response.content_length();

    let mut file = tokio::fs::File::create(dest).await?;
    let mut stream = response.bytes_stream();
    let mut hasher = Sha256::new();
    let mut downloaded = 0u64;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.with_context(|| format!("error leyendo la descarga de {url}"))?;
        file.write_all(&chunk).await?;
        hasher.update(&chunk);
        downloaded += chunk.len() as u64;
        progress(downloaded, total);
    }
    file.flush().await?;
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// Extrae un `.zip` o un `.tar.gz` (según la extensión) en `dest`. Falla si
/// alguna entrada apunta fuera del destino. Bloquea: usar `spawn_blocking`.
pub fn extract(archive: &Path, dest: &Path) -> Result<()> {
    if archive.extension().is_some_and(|e| e == "zip") {
        extract_zip(archive, dest)
    } else {
        extract_tar_gz(archive, dest)
    }
}

fn extract_zip(zip_path: &Path, dest_dir: &Path) -> Result<()> {
    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)?;

    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;
        if file.is_symlink() {
            continue;
        }
        let outpath = match file.enclosed_name() {
            Some(path) => dest_dir.join(path),
            None => bail!("El zip tiene una entrada (nº {i}) fuera del destino"),
        };

        if file.is_dir() {
            std::fs::create_dir_all(&outpath)?;
        } else {
            if let Some(p) = outpath.parent() {
                std::fs::create_dir_all(p)?;
            }
            let mut outfile = std::fs::File::create(&outpath)?;
            std::io::copy(&mut file, &mut outfile)?;

            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if outpath.file_name().unwrap_or_default() == "java" {
                    std::fs::set_permissions(&outpath, std::fs::Permissions::from_mode(0o755))?;
                }
            }
        }
    }
    Ok(())
}

fn open_tar_gz(path: &Path) -> Result<tar::Archive<flate2::read::GzDecoder<std::fs::File>>> {
    let file = std::fs::File::open(path)?;
    Ok(tar::Archive::new(flate2::read::GzDecoder::new(file)))
}

fn extract_tar_gz(archive_path: &Path, dest_dir: &Path) -> Result<()> {
    // Primera pasada: se rechaza el archivo entero antes de escribir nada.
    for entry in open_tar_gz(archive_path)?.entries()? {
        let entry = entry?;
        let path = entry.path()?;
        let inside = path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
        if !inside {
            bail!("Entrada fuera del destino en el tar: {}", path.display());
        }
    }
    std::fs::create_dir_all(dest_dir)?;
    // `unpack` además impide escribir a través de enlaces que apunten fuera.
    open_tar_gz(archive_path)?.unpack(dest_dir)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_with(path: &Path, names: &[&str]) {
        let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        for name in names {
            w.start_file(*name, opts).unwrap();
            w.write_all(b"x").unwrap();
        }
        w.finish().unwrap();
    }

    fn tar_gz_with(path: &Path, names: &[&str]) {
        let gz = flate2::write::GzEncoder::new(
            std::fs::File::create(path).unwrap(),
            flate2::Compression::fast(),
        );
        let mut builder = tar::Builder::new(gz);
        for name in names {
            // El nombre se escribe a mano: `tar` no deja crear rutas con `..`.
            let mut header = tar::Header::new_gnu();
            header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            header.set_size(1);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append(&header, &b"x"[..]).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap();
    }

    #[test]
    fn extracts_regular_entries() {
        let base = tempfile::tempdir().unwrap();
        for (file, build) in [
            ("t.zip", zip_with as fn(&Path, &[&str])),
            ("t.tar.gz", tar_gz_with),
        ] {
            let archive = base.path().join(file);
            build(&archive, &["ok/a.txt"]);
            let dest = base.path().join(format!("dest-{file}"));
            extract(&archive, &dest).unwrap();
            assert!(dest.join("ok/a.txt").exists(), "{file}");
        }
    }

    #[test]
    fn rejects_entries_that_escape_the_destination() {
        let base = tempfile::tempdir().unwrap();
        for (file, build) in [
            ("t.zip", zip_with as fn(&Path, &[&str])),
            ("t.tar.gz", tar_gz_with),
        ] {
            let archive = base.path().join(file);
            build(&archive, &["../evil"]);
            let dest = base.path().join(format!("dest-{file}"));
            assert!(extract(&archive, &dest).is_err(), "{file}");
            assert!(!base.path().join("evil").exists(), "{file}");
        }
    }
}
