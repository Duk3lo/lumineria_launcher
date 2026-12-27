//! Mods propios: `.jar` subidos a mano que no vienen de Modrinth/CurseForge.
//!
//! El jar se guarda dentro del pack en `_jars/<carpeta>/<archivo>` (excluido
//! del índice con `.packwizignore`) y junto a él se genera un
//! `<carpeta>/<nombre>.pw.toml` con `download.url` apuntando a la copia
//! publicada del jar. Así tanto packwiz-installer como la sincronización
//! nativa del launcher (que solo procesa metaarchivos) lo descargan y validan
//! con el hash.

use anyhow::{Context, Result};
use lumineria_common::packwiz::{ModDownload, ModMeta};
use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tokio::fs;

/// Carpeta del pack donde viven los jars propios.
pub const OWN_JARS_DIR: &str = "_jars";

const PACKWIZ_IGNORE: &str = ".packwizignore";
const IGNORE_LINE: &str = "_jars/";

/// Archivos que usa el agente para servir los jars propios. El mod se ve por su `.pw.toml`.
pub fn is_internal(rel_path: &str) -> bool {
    rel_path == PACKWIZ_IGNORE || rel_path.starts_with(IGNORE_LINE)
}

/// El `.pw.toml` (`meta_rel`, relativo al pack) apunta a un jar propio que ya no está en `_jars`.
pub async fn missing_jar(pack_dir: &Path, meta_rel: &str, meta: &ModMeta) -> bool {
    let own = |url: &String| url.contains(&format!("/{IGNORE_LINE}"));
    if !meta.download.url.as_ref().is_some_and(own) {
        return false;
    }
    let folder = Path::new(meta_rel).parent().unwrap_or(Path::new(""));
    let jar = pack_dir
        .join(OWN_JARS_DIR)
        .join(folder)
        .join(&meta.filename);
    !fs::try_exists(jar).await.unwrap_or(false)
}

/// Caracteres que se escapan en cada segmento de la URL.
const SEGMENT: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'/')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'[')
    .add(b']')
    .add(b'\\')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// URL pública del jar: `<pack_base_url>/_jars/<carpeta>/<archivo>`.
/// `pack_base_url` es la URL donde se publica el pack (sin `/` final).
pub fn jar_url(pack_base_url: &str, folder: &str, filename: &str) -> String {
    let mut url = format!("{}/{OWN_JARS_DIR}", pack_base_url.trim_end_matches('/'));
    for segment in folder.split('/').filter(|s| !s.is_empty()) {
        url.push('/');
        url.extend(utf8_percent_encode(segment, SEGMENT));
    }
    url.push('/');
    url.extend(utf8_percent_encode(filename, SEGMENT));
    url
}

/// Un mod enlazado pasa a ser propio: su ficha toma el nombre que tendrá la del
/// JAR para conservar lado y página. La URL la cambia [`store_own_jar`].
pub async fn adopt_meta(meta: &Path, pack_dir: &Path, folder: &str, filename: &str) -> Result<()> {
    let dest = meta_path(pack_dir, folder, filename);
    if meta != dest {
        anyhow::ensure!(
            !fs::try_exists(&dest).await?,
            "ya hay otro mod llamado {filename}"
        );
        fs::rename(meta, &dest).await?;
    }
    Ok(())
}

fn meta_path(pack_dir: &Path, folder: &str, filename: &str) -> PathBuf {
    let stem = Path::new(filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(filename);
    pack_dir.join(folder).join(format!("{stem}.pw.toml"))
}

/// Genera el contenido del `.pw.toml` para un jar propio.
pub fn build_meta(
    bytes: &[u8],
    folder: &str,
    filename: &str,
    pack_base_url: &str,
    side: &str,
) -> ModMeta {
    let name = Path::new(filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(filename)
        .to_string();
    ModMeta {
        name,
        filename: filename.to_string(),
        side: side.to_string(),
        website: None,
        download: ModDownload {
            url: Some(jar_url(pack_base_url, folder, filename)),
            hash_format: Some("sha256".to_string()),
            hash: Some(sha256_hex(bytes)),
        },
    }
}

async fn read_meta(path: &Path) -> Option<ModMeta> {
    let text = fs::read_to_string(path).await.ok()?;
    toml::from_str(&text).ok()
}

async fn write_meta(path: &Path, meta: &ModMeta) -> Result<()> {
    let text = toml::to_string(meta).context("no pude serializar el .pw.toml")?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).await?;
    }
    fs::write(path, text)
        .await
        .with_context(|| format!("no pude escribir {}", path.display()))
}

/// Añade `_jars/` a `.packwizignore` para que `packwiz refresh` no indexe
/// los jars como archivos sueltos.
async fn ensure_ignored(pack_dir: &Path) -> Result<()> {
    let path = pack_dir.join(PACKWIZ_IGNORE);
    let current = match fs::read_to_string(&path).await {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).context("no pude leer .packwizignore"),
    };
    if current.lines().any(|l| l.trim() == IGNORE_LINE) {
        return Ok(());
    }
    let mut updated = current;
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push_str(IGNORE_LINE);
    updated.push('\n');
    fs::write(&path, updated)
        .await
        .context("no pude escribir .packwizignore")
}

/// Guarda un jar propio en el pack y genera su `.pw.toml`. `folder` es la
/// carpeta relativa al pack (p. ej. `mods`). Si ya había un `.pw.toml`, se
/// conserva su `side`. Devuelve la ruta del metaarchivo.
pub async fn store_own_jar(
    pack_dir: &Path,
    folder: &str,
    filename: &str,
    bytes: &[u8],
    pack_base_url: &str,
) -> Result<PathBuf> {
    ensure_ignored(pack_dir).await?;
    let jar_dir = pack_dir.join(OWN_JARS_DIR).join(folder);
    fs::create_dir_all(&jar_dir).await?;
    fs::write(jar_dir.join(filename), bytes)
        .await
        .with_context(|| format!("no pude guardar {filename}"))?;

    let meta_file = meta_path(pack_dir, folder, filename);
    let (side, website) = read_meta(&meta_file)
        .await
        .map_or_else(|| ("both".to_string(), None), |m| (m.side, m.website));
    let meta = ModMeta {
        website,
        ..build_meta(bytes, folder, filename, pack_base_url, &side)
    };
    write_meta(&meta_file, &meta).await?;
    Ok(meta_file)
}

/// Reescribe la URL y el hash de los `.pw.toml` de los jars propios con la
/// URL definitiva del pack. Los jars cuyo `.pw.toml` se borró (p. ej. con
/// `packwiz remove`) se eliminan. Devuelve cuántos metaarchivos se
/// actualizaron. Hay que ejecutar `packwiz refresh` después.
pub async fn refresh_own_jars(pack_dir: &Path, pack_base_url: &str) -> Result<usize> {
    for rel in list_files(pack_dir).await? {
        if !rel.ends_with(".pw.toml") {
            continue;
        }
        if let Some(meta) = read_meta(&pack_dir.join(&rel)).await {
            anyhow::ensure!(
                !missing_jar(pack_dir, &rel, &meta).await,
                "falta el archivo {}. Volvé a incluirlo desde «Mods de tu estudio» o subilo de nuevo",
                meta.filename
            );
        }
    }
    let jars_root = pack_dir.join(OWN_JARS_DIR);
    if !fs::try_exists(&jars_root).await? {
        return Ok(0);
    }
    let mut updated = 0;
    for rel in list_files(&jars_root).await? {
        let (folder, filename) = match rel.rsplit_once('/') {
            Some((folder, filename)) => (folder.to_string(), filename.to_string()),
            None => (String::new(), rel.clone()),
        };
        let jar_path = jars_root.join(&rel);
        let meta_file = meta_path(pack_dir, &folder, &filename);
        let Some(existing) = read_meta(&meta_file).await else {
            fs::remove_file(&jar_path)
                .await
                .with_context(|| format!("no pude borrar el jar huérfano {rel}"))?;
            continue;
        };
        let bytes = fs::read(&jar_path)
            .await
            .with_context(|| format!("no pude leer {rel}"))?;
        let meta = ModMeta {
            name: existing.name,
            website: existing.website,
            ..build_meta(&bytes, &folder, &filename, pack_base_url, &existing.side)
        };
        write_meta(&meta_file, &meta).await?;
        updated += 1;
    }
    Ok(updated)
}

/// Copia los jars propios a la carpeta del servidor antes de sincronizarlo,
/// para que packwiz-installer los encuentre ya con el hash correcto y no
/// tenga que descargarlos de la URL pública (muchos routers domésticos no
/// permiten que la propia red acceda a su IP pública).
pub async fn stage_for_server(pack_dir: &Path, server_dir: &Path) -> Result<()> {
    let jars_root = pack_dir.join(OWN_JARS_DIR);
    if !fs::try_exists(&jars_root).await? {
        return Ok(());
    }
    for rel in list_files(&jars_root).await? {
        // Mod quitado del pack: su jar se borra al publicar y no debe volver al servidor.
        let (folder, filename) = rel.rsplit_once('/').unwrap_or(("", &rel));
        if !fs::try_exists(meta_path(pack_dir, folder, filename)).await? {
            continue;
        }
        let dest = server_dir.join(&rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).await?;
        }
        fs::copy(jars_root.join(&rel), &dest)
            .await
            .with_context(|| format!("no pude copiar {rel} al servidor"))?;
    }
    Ok(())
}

/// Lista los archivos regulares bajo `dir` como rutas relativas con `/`.
/// No sigue symlinks.
async fn list_files(dir: &Path) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut pending = vec![String::new()];
    while let Some(rel) = pending.pop() {
        let mut entries = fs::read_dir(dir.join(&rel)).await?;
        while let Some(entry) = entries.next_entry().await? {
            let name = entry.file_name().to_string_lossy().to_string();
            let child = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            let kind = entry.file_type().await?;
            if kind.is_dir() {
                pending.push(child);
            } else if kind.is_file() {
                out.push(child);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "https://lumineria.duckdns.org/evento";

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn jar_url_escapes_segments() {
        assert_eq!(
            jar_url(BASE, "mods", "mi mod#1.jar"),
            "https://lumineria.duckdns.org/evento/_jars/mods/mi%20mod%231.jar"
        );
    }

    #[tokio::test]
    async fn store_own_jar_writes_meta_with_correct_hash() {
        let dir = tempfile::tempdir().unwrap();
        let jar = b"PK\x03\x04 jar de prueba";
        let meta_file = store_own_jar(dir.path(), "mods", "propio.jar", jar, BASE)
            .await
            .unwrap();

        assert_eq!(meta_file, dir.path().join("mods/propio.pw.toml"));
        assert_eq!(
            fs::read(dir.path().join("_jars/mods/propio.jar"))
                .await
                .unwrap(),
            jar
        );
        let meta = read_meta(&meta_file).await.unwrap();
        assert_eq!(meta.filename, "propio.jar");
        assert_eq!(meta.side, "both");
        assert_eq!(meta.download.hash_format.as_deref(), Some("sha256"));
        assert_eq!(meta.download.hash, Some(sha256_hex(jar)));
        assert_eq!(
            meta.download.url.as_deref(),
            Some(format!("{BASE}/_jars/mods/propio.jar").as_str())
        );

        let ignore = fs::read_to_string(dir.path().join(PACKWIZ_IGNORE))
            .await
            .unwrap();
        assert_eq!(ignore, "_jars/\n");
        // Repetir no duplica la línea.
        store_own_jar(dir.path(), "mods", "propio.jar", jar, BASE)
            .await
            .unwrap();
        let ignore = fs::read_to_string(dir.path().join(PACKWIZ_IGNORE))
            .await
            .unwrap();
        assert_eq!(ignore, "_jars/\n");
    }

    #[tokio::test]
    async fn refresh_rewrites_url_keeps_side_and_drops_orphans() {
        let dir = tempfile::tempdir().unwrap();
        let meta_file = store_own_jar(dir.path(), "mods", "a.jar", b"a", BASE)
            .await
            .unwrap();
        store_own_jar(dir.path(), "mods", "b.jar", b"b", BASE)
            .await
            .unwrap();
        let mut meta = read_meta(&meta_file).await.unwrap();
        meta.side = "client".to_string();
        write_meta(&meta_file, &meta).await.unwrap();
        fs::remove_file(dir.path().join("mods/b.pw.toml"))
            .await
            .unwrap();

        let updated = refresh_own_jars(dir.path(), "https://otro.example/pack")
            .await
            .unwrap();

        assert_eq!(updated, 1);
        let meta = read_meta(&meta_file).await.unwrap();
        assert_eq!(meta.side, "client");
        assert_eq!(
            meta.download.url.as_deref(),
            Some("https://otro.example/pack/_jars/mods/a.jar")
        );
        assert_eq!(meta.download.hash, Some(sha256_hex(b"a")));
        assert!(!dir.path().join("_jars/mods/b.jar").exists());
    }

    #[tokio::test]
    async fn stage_copies_jars_into_server_dir() {
        let pack = tempfile::tempdir().unwrap();
        let server = tempfile::tempdir().unwrap();
        store_own_jar(pack.path(), "mods", "a.jar", b"a", BASE)
            .await
            .unwrap();
        stage_for_server(pack.path(), server.path()).await.unwrap();
        assert_eq!(
            fs::read(server.path().join("mods/a.jar")).await.unwrap(),
            b"a"
        );
    }
}
