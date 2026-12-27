//! Un `.jar` subido al pack se añade por enlace si Modrinth o CurseForge lo
//! conocen. La búsqueda es por el hash exacto del archivo, nunca por su nombre.
//! Tras añadir por enlace se comprueba que el hash del `.pw.toml` coincide con
//! el del archivo del usuario; si no coincide se deshace y el jar se sube.

use super::mods::snapshot_pw_tomls;
use futures_util::future::BoxFuture;
use lumineria_common::packwiz::ModMeta;
use serde::Deserialize;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;

const MODRINTH_VERSION_FILE: &str = "https://api.modrinth.com/v2/version_file";
const USER_AGENT: &str = "lumineria-agent";
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(15);
const PACKWIZ_TIMEOUT: Duration = Duration::from_secs(180);
/// Ficheros del pack que `packwiz curseforge detect` necesita en su carpeta de trabajo.
const PACK_FILES: [&str; 2] = ["pack.toml", "index.toml"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LinkSource {
    Modrinth,
    CurseForge,
}

impl LinkSource {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Modrinth => "Modrinth",
            Self::CurseForge => "CurseForge",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum LinkOutcome {
    Linked(LinkSource),
    /// No hay enlace verificable: el archivo se sube como antes.
    Upload {
        reason: String,
    },
}

/// Versión de Modrinth que contiene el archivo exacto del usuario.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ModrinthHit {
    pub project_id: String,
    pub version_id: String,
    /// Nombre que Modrinth da al archivo dentro de la versión. Se elige por hash.
    pub filename: String,
}

/// Lo que este módulo pide fuera: red y packwiz. Separado para probar la
/// decisión con respuestas simuladas.
pub(super) trait LinkBackend: Sync {
    /// `Ok(None)` si Modrinth no conoce ese hash.
    fn modrinth_lookup<'a>(
        &'a self,
        sha1: &'a str,
    ) -> BoxFuture<'a, Result<Option<ModrinthHit>, String>>;
    /// `packwiz modrinth add` con el proyecto y la versión exactos.
    fn modrinth_add<'a>(
        &'a self,
        pack_dir: &'a Path,
        hit: &'a ModrinthHit,
        meta_folder: &'a str,
    ) -> BoxFuture<'a, Result<(), String>>;
    /// `packwiz curseforge detect` en `stage`, un pack mínimo con solo el jar.
    fn curseforge_detect<'a>(
        &'a self,
        stage: &'a Path,
        meta_folder: &'a str,
    ) -> BoxFuture<'a, Result<(), String>>;
    /// `packwiz refresh` del pack.
    fn refresh<'a>(&'a self, pack_dir: &'a Path) -> BoxFuture<'a, Result<(), String>>;
}

/// El jar que se intenta enlazar. `meta_folder` es la carpeta del pack
/// relativa a la raíz del pack (`.` para la raíz).
pub(super) struct JarFile<'a> {
    pub name: &'a str,
    pub bytes: &'a [u8],
    pub meta_folder: &'a str,
}

/// Decide si el jar se añade por enlace. Nunca deja `.pw.toml` sin verificar.
pub(super) async fn try_link(
    backend: &dyn LinkBackend,
    pack_dir: &Path,
    stage_parent: &Path,
    jar: &JarFile<'_>,
) -> LinkOutcome {
    let sha1 = hex_digest::<Sha1>(jar.bytes);
    let modrinth_reason = match backend.modrinth_lookup(&sha1).await {
        Ok(Some(hit)) => match add_from_modrinth(backend, pack_dir, &hit, jar).await {
            Ok(()) => return LinkOutcome::Linked(LinkSource::Modrinth),
            Err(reason) => reason,
        },
        Ok(None) => "no está en Modrinth".to_string(),
        Err(e) => format!("Modrinth no respondió ({e})"),
    };
    match add_from_curseforge(backend, pack_dir, stage_parent, jar).await {
        Ok(()) => LinkOutcome::Linked(LinkSource::CurseForge),
        Err(reason) => LinkOutcome::Upload {
            reason: format!("{modrinth_reason}; CurseForge: {reason}"),
        },
    }
}

async fn add_from_modrinth(
    backend: &dyn LinkBackend,
    pack_dir: &Path,
    hit: &ModrinthHit,
    jar: &JarFile<'_>,
) -> Result<(), String> {
    let before: HashSet<PathBuf> = snapshot_pw_tomls(pack_dir)
        .await
        .into_iter()
        .map(|(path, _)| path)
        .collect();
    let added = backend.modrinth_add(pack_dir, hit, jar.meta_folder).await;
    let new_metas: Vec<(PathBuf, Vec<u8>)> = snapshot_pw_tomls(pack_dir)
        .await
        .into_iter()
        .filter(|(path, _)| !before.contains(path))
        .collect();
    let verified = new_metas
        .iter()
        .any(|(_, meta)| meta_bytes_match(meta, jar.bytes));
    if added.is_ok() && verified {
        return Ok(());
    }

    undo(backend, pack_dir, &new_metas).await?;
    match added {
        Err(e) => Err(format!("packwiz no pudo añadirlo desde Modrinth ({e})")),
        Ok(()) => Err("el hash de Modrinth no coincide con tu archivo".to_string()),
    }
}

async fn add_from_curseforge(
    backend: &dyn LinkBackend,
    pack_dir: &Path,
    stage_parent: &Path,
    jar: &JarFile<'_>,
) -> Result<(), String> {
    let stage = tempfile::Builder::new()
        .prefix("lumineria-cf-")
        .tempdir_in(stage_parent)
        .map_err(|e| format!("no pude crear una carpeta temporal ({e})"))?;
    for name in PACK_FILES {
        tokio::fs::copy(pack_dir.join(name), stage.path().join(name))
            .await
            .map_err(|e| format!("no pude copiar {name} ({e})"))?;
    }
    let mods = stage.path().join("mods");
    tokio::fs::create_dir_all(&mods)
        .await
        .map_err(|e| format!("no pude preparar la carpeta temporal ({e})"))?;
    tokio::fs::write(mods.join(jar.name), jar.bytes)
        .await
        .map_err(|e| format!("no pude copiar el jar a la carpeta temporal ({e})"))?;

    backend
        .curseforge_detect(stage.path(), jar.meta_folder)
        .await?;

    let found = snapshot_pw_tomls(stage.path())
        .await
        .into_iter()
        .find(|(_, meta)| meta_bytes_match(meta, jar.bytes));
    let Some((meta_path, meta)) = found else {
        return Err("CurseForge no lo reconoce por su huella exacta".to_string());
    };
    let Some(file_name) = meta_path.file_name() else {
        return Err("el .pw.toml de CurseForge no tiene nombre".to_string());
    };
    let target = pack_dir.join(jar.meta_folder).join(file_name);
    let exists = tokio::fs::try_exists(&target)
        .await
        .map_err(|e| format!("no pude mirar el pack ({e})"))?;
    if exists {
        return Err(format!("ya existe {}", file_name.to_string_lossy()));
    }
    if let Some(parent) = target.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| format!("no pude crear la carpeta del pack ({e})"))?;
    }
    tokio::fs::write(&target, &meta)
        .await
        .map_err(|e| format!("no pude guardar el .pw.toml ({e})"))?;
    if let Err(e) = backend.refresh(pack_dir).await {
        undo(backend, pack_dir, &[(target, meta)]).await?;
        return Err(e);
    }
    Ok(())
}

/// Borra los `.pw.toml` recién añadidos y reindexa el pack.
async fn undo(
    backend: &dyn LinkBackend,
    pack_dir: &Path,
    added: &[(PathBuf, Vec<u8>)],
) -> Result<(), String> {
    for (path, _) in added {
        tokio::fs::remove_file(path)
            .await
            .map_err(|e| format!("no pude deshacer {} ({e})", path.display()))?;
    }
    backend.refresh(pack_dir).await
}

/// `.pw.toml` que ya describe este mismo archivo (mismo hash), si existe.
pub(super) async fn find_duplicate(pack_dir: &Path, bytes: &[u8]) -> Option<PathBuf> {
    for (path, raw) in snapshot_pw_tomls(pack_dir).await {
        if !meta_bytes_match(&raw, bytes) {
            continue;
        }
        let rel = path.strip_prefix(pack_dir).unwrap_or(&path);
        let meta = std::str::from_utf8(&raw)
            .ok()
            .and_then(|text| toml::from_str::<ModMeta>(text).ok())?;
        // Si se perdió su jar hay que volver a guardarlo.
        if !crate::own_mods::missing_jar(pack_dir, &rel.to_string_lossy(), &meta).await {
            return Some(path);
        }
    }
    None
}

/// La ficha descarga de una release de GitHub que ya no existe. Ante la duda
/// (sin red, otro error) se da por buena.
pub(super) async fn release_is_gone(meta: &Path) -> bool {
    let url = tokio::fs::read_to_string(meta)
        .await
        .ok()
        .and_then(|text| toml::from_str::<ModMeta>(&text).ok())
        .and_then(|meta| meta.download.url)
        .filter(|url| url.starts_with("https://github.com/"));
    let (Some(url), Ok(client)) = (
        url,
        reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(LOOKUP_TIMEOUT)
            .build(),
    ) else {
        return false;
    };
    let response = client.head(url).send().await;
    response.is_ok_and(|r| r.status() == reqwest::StatusCode::NOT_FOUND)
}

/// Comprueba si un `.pw.toml` (en bytes) describe el archivo `bytes`.
fn meta_bytes_match(meta: &[u8], bytes: &[u8]) -> bool {
    let Some(meta) = std::str::from_utf8(meta)
        .ok()
        .and_then(|text| toml::from_str::<ModMeta>(text).ok())
    else {
        return false;
    };
    match (
        meta.download.hash_format.as_deref(),
        meta.download.hash.as_deref(),
    ) {
        (Some(format), Some(hash)) => {
            digest_hex(format, bytes).is_some_and(|digest| digest.eq_ignore_ascii_case(hash))
        }
        _ => false,
    }
}

/// Hash en hexadecimal con el algoritmo de packwiz. Solo sha1, sha256 y sha512.
fn digest_hex(format: &str, bytes: &[u8]) -> Option<String> {
    Some(match format {
        "sha1" => hex_digest::<Sha1>(bytes),
        "sha256" => hex_digest::<Sha256>(bytes),
        "sha512" => hex_digest::<Sha512>(bytes),
        _ => return None,
    })
}

fn hex_digest<D: Digest>(bytes: &[u8]) -> String {
    D::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Deserialize)]
struct ModrinthVersion {
    id: String,
    project_id: String,
    files: Vec<ModrinthVersionFile>,
}

#[derive(Deserialize)]
struct ModrinthVersionFile {
    filename: String,
    hashes: ModrinthHashes,
}

#[derive(Deserialize)]
struct ModrinthHashes {
    sha1: String,
}

/// Solo el hash viaja a Modrinth: ni nombre ni contenido del archivo.
fn version_file_url(sha1: &str) -> String {
    format!("{MODRINTH_VERSION_FILE}/{sha1}?algorithm=sha1")
}

/// Versión de Modrinth que contiene el archivo con ese `sha1`, si lo hay.
fn hit_for_sha1(version: ModrinthVersion, sha1: &str) -> Option<ModrinthHit> {
    let ModrinthVersion {
        id,
        project_id,
        files,
    } = version;
    files
        .into_iter()
        .find(|file| file.hashes.sha1.eq_ignore_ascii_case(sha1))
        .map(|file| ModrinthHit {
            project_id,
            version_id: id,
            filename: file.filename,
        })
}

async fn lookup_modrinth(sha1: &str) -> Result<Option<ModrinthHit>, String> {
    let client = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(LOOKUP_TIMEOUT)
        .build()
        .map_err(|e| e.to_string())?;
    let response = client
        .get(version_file_url(sha1))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let version: ModrinthVersion = response
        .error_for_status()
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    Ok(hit_for_sha1(version, sha1))
}

/// Ejecuta packwiz en `dir`. Un fallo devuelve la última línea de su salida.
async fn run_packwiz(bin: &Path, dir: &Path, args: &[&str]) -> Result<(), String> {
    let mut command = Command::new(bin);
    command.args(args).current_dir(dir).kill_on_drop(true);
    let output = tokio::time::timeout(PACKWIZ_TIMEOUT, command.output())
        .await
        .map_err(|_| "packwiz tardó demasiado".to_string())?
        .map_err(|e| format!("no pude ejecutar packwiz ({e})"))?;
    if output.status.success() {
        return Ok(());
    }
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let last = text
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("sin detalle");
    Err(format!("packwiz falló: {}", last.trim()))
}

/// Backend real: la red de Modrinth y el binario de packwiz.
pub(super) struct PackwizBackend {
    pub bin: PathBuf,
}

impl LinkBackend for PackwizBackend {
    fn modrinth_lookup<'a>(
        &'a self,
        sha1: &'a str,
    ) -> BoxFuture<'a, Result<Option<ModrinthHit>, String>> {
        Box::pin(lookup_modrinth(sha1))
    }

    fn modrinth_add<'a>(
        &'a self,
        pack_dir: &'a Path,
        hit: &'a ModrinthHit,
        meta_folder: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            run_packwiz(
                &self.bin,
                pack_dir,
                &[
                    "modrinth",
                    "add",
                    "--project-id",
                    hit.project_id.as_str(),
                    "--version-id",
                    hit.version_id.as_str(),
                    "--version-filename",
                    hit.filename.as_str(),
                    "--meta-folder",
                    meta_folder,
                    "-y",
                ],
            )
            .await
        })
    }

    fn curseforge_detect<'a>(
        &'a self,
        stage: &'a Path,
        meta_folder: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            // Con la red caída packwiz sale con código 0 y sin metadatos: el
            // resultado se comprueba después mirando los `.pw.toml`.
            run_packwiz(
                &self.bin,
                stage,
                &["curseforge", "detect", "-y", "--meta-folder", meta_folder],
            )
            .await
        })
    }

    fn refresh<'a>(&'a self, pack_dir: &'a Path) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            crate::system::packwiz::refresh(pack_dir)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// Respuestas simuladas: escribe `.pw.toml` como lo haría packwiz.
    struct Fake {
        lookup: Result<Option<ModrinthHit>, String>,
        add_result: Result<(), String>,
        /// `(hash-format, hash)` del `.pw.toml` que deja `modrinth add`.
        add_meta: Option<(&'static str, String)>,
        detect_result: Result<(), String>,
        /// `(hash-format, hash)` del `.pw.toml` que deja `curseforge detect`.
        detect_meta: Option<(&'static str, String)>,
        refreshes: std::sync::Mutex<VecDeque<Result<(), String>>>,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                lookup: Ok(None),
                add_result: Ok(()),
                add_meta: None,
                detect_result: Ok(()),
                detect_meta: None,
                refreshes: std::sync::Mutex::new(VecDeque::new()),
            }
        }
    }

    fn hit() -> ModrinthHit {
        ModrinthHit {
            project_id: "P1".into(),
            version_id: "V1".into(),
            filename: "mod-1.0.jar".into(),
        }
    }

    fn meta_toml(format: &str, hash: &str) -> String {
        format!(
            "name = \"Mod\"\nfilename = \"mod.jar\"\nside = \"both\"\n\n[download]\nhash-format = \"{format}\"\nhash = \"{hash}\"\n"
        )
    }

    fn write_meta(dir: &Path, name: &str, format: &str, hash: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(name), meta_toml(format, hash)).unwrap();
    }

    impl LinkBackend for Fake {
        fn modrinth_lookup<'a>(
            &'a self,
            _sha1: &'a str,
        ) -> BoxFuture<'a, Result<Option<ModrinthHit>, String>> {
            let result = self.lookup.clone();
            Box::pin(async move { result })
        }

        fn modrinth_add<'a>(
            &'a self,
            pack_dir: &'a Path,
            _hit: &'a ModrinthHit,
            meta_folder: &'a str,
        ) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async move {
                if let Some((format, hash)) = &self.add_meta {
                    write_meta(&pack_dir.join(meta_folder), "mod.pw.toml", format, hash);
                }
                self.add_result.clone()
            })
        }

        fn curseforge_detect<'a>(
            &'a self,
            stage: &'a Path,
            meta_folder: &'a str,
        ) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async move {
                if let Some((format, hash)) = &self.detect_meta {
                    write_meta(&stage.join(meta_folder), "cf-mod.pw.toml", format, hash);
                }
                self.detect_result.clone()
            })
        }

        fn refresh<'a>(&'a self, _pack_dir: &'a Path) -> BoxFuture<'a, Result<(), String>> {
            let next = self.refreshes.lock().unwrap().pop_front().unwrap_or(Ok(()));
            Box::pin(async move { next })
        }
    }

    /// Pack vacío con `pack.toml`/`index.toml` y la carpeta `mods`.
    fn temp_pack() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let pack = tmp.path().join("server/packwiz");
        std::fs::create_dir_all(pack.join("mods")).unwrap();
        std::fs::write(pack.join("pack.toml"), "name = \"P\"\n").unwrap();
        std::fs::write(pack.join("index.toml"), "hash-format = \"sha256\"\n").unwrap();
        (tmp, pack)
    }

    fn jar_for(bytes: &[u8]) -> JarFile<'_> {
        JarFile {
            name: "mod.jar",
            bytes,
            meta_folder: "mods",
        }
    }

    fn sha512(bytes: &[u8]) -> String {
        hex_digest::<Sha512>(bytes)
    }

    #[tokio::test]
    async fn modrinth_hit_with_same_hash_links_from_modrinth() {
        let (tmp, pack) = temp_pack();
        let bytes = b"jar de prueba";
        let fake = Fake {
            lookup: Ok(Some(hit())),
            add_meta: Some(("sha512", sha512(bytes))),
            ..Fake::new()
        };
        let outcome = try_link(&fake, &pack, tmp.path(), &jar_for(bytes)).await;
        assert_eq!(outcome, LinkOutcome::Linked(LinkSource::Modrinth));
        assert!(pack.join("mods/mod.pw.toml").exists());
    }

    #[tokio::test]
    async fn modrinth_meta_with_other_hash_is_undone_and_uploaded() {
        let (tmp, pack) = temp_pack();
        let fake = Fake {
            lookup: Ok(Some(hit())),
            add_meta: Some(("sha512", sha512(b"otro archivo"))),
            ..Fake::new()
        };
        let outcome = try_link(&fake, &pack, tmp.path(), &jar_for(b"mio")).await;
        assert!(matches!(outcome, LinkOutcome::Upload { .. }));
        assert!(!pack.join("mods/mod.pw.toml").exists());
    }

    #[tokio::test]
    async fn modrinth_network_error_falls_back_to_curseforge() {
        let (tmp, pack) = temp_pack();
        let bytes = b"jar cf";
        let fake = Fake {
            lookup: Err("timeout".into()),
            detect_meta: Some(("sha1", hex_digest::<Sha1>(bytes))),
            ..Fake::new()
        };
        let outcome = try_link(&fake, &pack, tmp.path(), &jar_for(bytes)).await;
        assert_eq!(outcome, LinkOutcome::Linked(LinkSource::CurseForge));
        assert!(pack.join("mods/cf-mod.pw.toml").exists());
    }

    #[tokio::test]
    async fn failed_modrinth_add_leaves_no_meta_behind() {
        let (tmp, pack) = temp_pack();
        let bytes = b"jar roto";
        let fake = Fake {
            lookup: Ok(Some(hit())),
            add_result: Err("version gone".into()),
            add_meta: Some(("sha512", sha512(bytes))),
            ..Fake::new()
        };
        let outcome = try_link(&fake, &pack, tmp.path(), &jar_for(bytes)).await;
        let LinkOutcome::Upload { reason } = outcome else {
            panic!("debería subirse el archivo");
        };
        assert!(reason.contains("packwiz no pudo añadirlo"), "{reason}");
        assert!(!pack.join("mods/mod.pw.toml").exists());
    }

    #[tokio::test]
    async fn unknown_file_is_uploaded_with_reason() {
        let (tmp, pack) = temp_pack();
        let outcome = try_link(&Fake::new(), &pack, tmp.path(), &jar_for(b"x")).await;
        let LinkOutcome::Upload { reason } = outcome else {
            panic!("debería subirse el archivo");
        };
        assert!(reason.contains("no está en Modrinth"), "{reason}");
        assert!(reason.contains("CurseForge"), "{reason}");
    }

    #[tokio::test]
    async fn curseforge_meta_must_match_the_file() {
        let (tmp, pack) = temp_pack();
        let fake = Fake {
            detect_meta: Some(("sha1", hex_digest::<Sha1>(b"otro"))),
            ..Fake::new()
        };
        let outcome = try_link(&fake, &pack, tmp.path(), &jar_for(b"mio")).await;
        assert!(matches!(outcome, LinkOutcome::Upload { .. }));
        assert!(!pack.join("mods/cf-mod.pw.toml").exists());
    }

    #[tokio::test]
    async fn curseforge_meta_with_unverifiable_hash_is_not_linked() {
        let (tmp, pack) = temp_pack();
        let bytes = b"murmur";
        let fake = Fake {
            detect_meta: Some(("murmur2", "123".into())),
            ..Fake::new()
        };
        let outcome = try_link(&fake, &pack, tmp.path(), &jar_for(bytes)).await;
        assert!(matches!(outcome, LinkOutcome::Upload { .. }));
    }

    #[tokio::test]
    async fn failed_refresh_after_curseforge_copy_is_undone() {
        let (tmp, pack) = temp_pack();
        let bytes = b"cf";
        let fake = Fake {
            detect_meta: Some(("sha1", hex_digest::<Sha1>(bytes))),
            ..Fake::new()
        };
        fake.refreshes
            .lock()
            .unwrap()
            .push_back(Err("index roto".into()));
        let outcome = try_link(&fake, &pack, tmp.path(), &jar_for(bytes)).await;
        assert!(matches!(outcome, LinkOutcome::Upload { .. }));
        assert!(!pack.join("mods/cf-mod.pw.toml").exists());
    }

    #[tokio::test]
    async fn duplicate_is_found_by_hash_not_by_name() {
        let (_tmp, pack) = temp_pack();
        let bytes = b"ya estaba";
        write_meta(
            &pack.join("mods"),
            "distinto-nombre.pw.toml",
            "sha256",
            &hex_digest::<Sha256>(bytes),
        );
        assert_eq!(
            find_duplicate(&pack, bytes).await,
            Some(pack.join("mods/distinto-nombre.pw.toml"))
        );
        assert_eq!(find_duplicate(&pack, b"otro").await, None);
    }

    #[test]
    fn modrinth_version_file_matches_only_the_exact_sha1() {
        let json = r#"{
            "id": "V1", "project_id": "P1",
            "files": [
                {"filename": "a-1.jar", "hashes": {"sha1": "aaaa", "sha512": "x"}},
                {"filename": "b-1.jar", "hashes": {"sha1": "BBBB", "sha512": "y"}}
            ]
        }"#;
        let version: ModrinthVersion = serde_json::from_str(json).unwrap();
        let found = hit_for_sha1(version, "bbbb").unwrap();
        assert_eq!(found.filename, "b-1.jar");
        assert_eq!(found.project_id, "P1");
        assert_eq!(found.version_id, "V1");

        let version: ModrinthVersion = serde_json::from_str(json).unwrap();
        assert_eq!(hit_for_sha1(version, "cccc"), None);
    }

    #[test]
    fn modrinth_query_contains_only_the_hash() {
        assert_eq!(
            version_file_url("abc123"),
            "https://api.modrinth.com/v2/version_file/abc123?algorithm=sha1"
        );
    }

    #[test]
    fn meta_hash_formats_are_checked_only_when_known() {
        let bytes = b"contenido";
        assert!(meta_bytes_match(
            meta_toml("sha1", &hex_digest::<Sha1>(bytes)).as_bytes(),
            bytes
        ));
        assert!(meta_bytes_match(
            meta_toml("sha256", &hex_digest::<Sha256>(bytes)).as_bytes(),
            bytes
        ));
        assert!(meta_bytes_match(
            meta_toml("sha512", &sha512(bytes)).as_bytes(),
            bytes
        ));
        assert!(!meta_bytes_match(meta_toml("md5", "00").as_bytes(), bytes));
        assert!(!meta_bytes_match(b"no es toml [[", bytes));
    }
}
