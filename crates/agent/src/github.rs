//! Publicación en GitHub Pages sin `git` ni servidor propio: sube una carpeta a un
//! repositorio con la API Git. Cada publicación es un commit sobre el anterior: solo toca lo
//! suyo y GitHub la rechaza si otra persona publicó entre medias.
//!
//! El token vive en `<root>/.github_token` (0600) y nunca se imprime ni se devuelve a la UI.

use anyhow::{bail, Context, Result};
use base64::Engine;
use futures_util::{stream, StreamExt};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

const API: &str = "https://api.github.com";
const UA: &str = "LumineriaManager/2.0";
const NOJEKYLL: &str = ".nojekyll";
/// La API de blobs admite hasta 100 MB; se deja margen.
const MAX_FILE_BYTES: u64 = 95 * 1024 * 1024;

/// Token que no se escribe en logs aunque alguien haga `{:?}`.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(pub String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

pub fn token_path(root: &Path) -> PathBuf {
    root.join(".github_token")
}

pub fn load_token(root: &Path) -> Option<Secret> {
    let raw = std::fs::read_to_string(token_path(root)).ok()?;
    let token = raw.trim();
    (!token.is_empty()).then(|| Secret(token.to_string()))
}

pub fn save_token(root: &Path, token: &str) -> Result<()> {
    let path = token_path(root);
    std::fs::write(&path, format!("{}\n", token.trim()))
        .with_context(|| format!("no pude guardar {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Prefijo de los accesos de una sesión iniciada desde el manager.
const SESSION_PREFIX: &str = "ghu_";

/// Cambia el acceso guardado por otro más nuevo de una sesión. `false` si no había sesión:
/// un token pegado a mano no se sustituye.
pub fn renew_token(root: &Path, token: &str) -> Result<bool> {
    let session = |t: &str| {
        t.starts_with(SESSION_PREFIX) && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    if !session(token) || !load_token(root).is_some_and(|saved| session(&saved.0)) {
        return Ok(false);
    }
    save_token(root, token)?;
    Ok(true)
}

pub fn clear_token(root: &Path) {
    let _ = std::fs::remove_file(token_path(root));
}

/// `owner/nombre`, solo caracteres que GitHub admite.
pub fn validate_repo(repo: &str) -> Result<(), String> {
    let ok_part = |s: &str| {
        !s.is_empty()
            && s.len() <= 100
            && s != "."
            && s != ".."
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    match repo.split_once('/') {
        Some((owner, name)) if ok_part(owner) && ok_part(name) => Ok(()),
        _ => Err("El repositorio debe tener la forma usuario/nombre".into()),
    }
}

/// URL pública de GitHub Pages para `owner/nombre`.
pub fn pages_url(repo: &str) -> String {
    let (owner, name) = repo.split_once('/').unwrap_or((repo, ""));
    format!("https://{}.github.io/{name}", owner.to_ascii_lowercase())
}

/// SHA-1 que Git asigna a un blob: `sha1("blob <len>\0" + contenido)`.
pub fn git_blob_sha(bytes: &[u8]) -> String {
    let mut hasher = Sha1::new();
    hasher.update(format!("blob {}\0", bytes.len()).as_bytes());
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub uploaded: usize,
    pub deleted: usize,
    pub unchanged: usize,
    pub committed: bool,
    /// Revisión del repositorio al terminar.
    pub head: String,
}

/// Qué parte del sitio toca una publicación.
#[derive(Debug, Default)]
pub struct Upload<'a> {
    pub message: &'a str,
    /// Revisión de la que parte. Si la rama ya no está ahí, no se publica nada.
    pub parent: Option<&'a str>,
    /// Pack que se iguala a la carpeta local, borrando lo que sobre.
    pub pack: Option<&'a str>,
    /// Archivo de la raíz que se actualiza.
    pub file: &'a str,
}

impl Upload<'_> {
    fn in_pack(&self, path: &str) -> bool {
        self.pack
            .and_then(|key| path.strip_prefix(key))
            .is_some_and(|rest| rest.starts_with('/'))
    }

    fn includes(&self, path: &str) -> bool {
        path == self.file || path == NOJEKYLL || path.starts_with("images/") || self.in_pack(path)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFile {
    pub sha: String,
    pub size: u64,
}

/// Archivos publicados: ruta → blob.
pub type RemoteFiles = BTreeMap<String, RemoteFile>;

#[cfg(test)]
pub(crate) static TEST_API: std::sync::OnceLock<String> = std::sync::OnceLock::new();

fn api() -> &'static str {
    #[cfg(test)]
    if let Some(url) = TEST_API.get() {
        return url;
    }
    API
}

/// Conexión con un repositorio.
pub struct Gh {
    client: reqwest::Client,
    repo: String,
    token: String,
}

impl Gh {
    pub fn connect(repo: &str, token: &Secret) -> Result<Self> {
        validate_repo(repo).map_err(anyhow::Error::msg)?;
        Ok(Self {
            client: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(15))
                .timeout(Duration::from_secs(120))
                .build()
                .context("no pude construir el cliente HTTP")?,
            repo: repo.to_string(),
            token: token.0.clone(),
        })
    }

    /// Rama por defecto (ahí se publica Pages).
    async fn branch(&self) -> Result<String> {
        let info = self
            .json(
                self.req(reqwest::Method::GET, ""),
                "consultar el repositorio",
            )
            .await
            .context("¿existe el repositorio y el token tiene acceso de escritura (Contents)?")?;
        Ok(info["default_branch"]
            .as_str()
            .unwrap_or("main")
            .to_string())
    }

    /// Revisión publicada; `None` si el repositorio está vacío.
    pub async fn head(&self) -> Result<Option<String>> {
        head_commit(self, &self.branch().await?).await
    }

    /// Árbol de la revisión `head`: su sha y sus archivos.
    pub async fn files(&self, head: &str) -> Result<(String, RemoteFiles)> {
        let commit = self
            .json(
                self.req(reqwest::Method::GET, &format!("/git/commits/{head}")),
                "leer el commit",
            )
            .await?;
        let base = commit["tree"]["sha"]
            .as_str()
            .context("commit sin árbol")?
            .to_string();
        let tree = self
            .json(
                self.req(
                    reqwest::Method::GET,
                    &format!("/git/trees/{base}?recursive=1"),
                ),
                "leer el árbol",
            )
            .await?;
        if tree["truncated"].as_bool() == Some(true) {
            bail!("El repositorio es demasiado grande para sincronizarlo por la API");
        }
        let files = tree["tree"]
            .as_array()
            .context("árbol sin archivos")?
            .iter()
            // 120000 es un enlace simbólico: no se sigue ni se descarga.
            .filter(|i| i["type"] == "blob" && i["mode"] != "120000")
            .filter_map(|i| {
                Some((
                    i["path"].as_str()?.to_string(),
                    RemoteFile {
                        sha: i["sha"].as_str()?.to_string(),
                        size: i["size"].as_u64().unwrap_or(0),
                    },
                ))
            })
            .collect();
        Ok((base, files))
    }

    /// Descarga un archivo y comprueba que es el que dice el árbol.
    pub async fn download(&self, file: &RemoteFile) -> Result<Vec<u8>> {
        anyhow::ensure!(
            file.size <= MAX_FILE_BYTES,
            "hay un archivo publicado demasiado grande"
        );
        let resp = self
            .req(reqwest::Method::GET, &format!("/git/blobs/{}", file.sha))
            .header("Accept", "application/vnd.github.raw+json")
            .send()
            .await
            .context("error de red (descargar un archivo)")?;
        let status = resp.status();
        anyhow::ensure!(
            status.is_success(),
            "GitHub respondió {status} al descargar un archivo"
        );
        let bytes = resp.bytes().await.context("descarga interrumpida")?;
        anyhow::ensure!(
            git_blob_sha(&bytes) == file.sha,
            "un archivo descargado no coincide con el publicado"
        );
        Ok(bytes.to_vec())
    }

    fn req(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("{}/repos/{}{path}", api(), self.repo))
            .bearer_auth(&self.token)
            .header("X-GitHub-Api-Version", "2022-11-28")
            .header("User-Agent", UA)
    }

    /// Llama y devuelve el JSON; con error HTTP incluye el mensaje de GitHub.
    async fn json(&self, rb: reqwest::RequestBuilder, what: &str) -> Result<Value> {
        let resp = rb
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            .with_context(|| format!("error de red ({what})"))?;
        let status = resp.status();
        let body: Value = resp.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            let msg = body["message"].as_str().unwrap_or("sin detalle");
            bail!("GitHub respondió {status} en {what}: {msg}");
        }
        Ok(body)
    }
}

/// Lista los archivos de `dir` (ruta relativa con `/`) sin seguir symlinks.
pub fn collect_files(dir: &Path) -> Result<BTreeMap<String, PathBuf>> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, PathBuf>) -> Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let kind = entry.file_type()?;
            if entry.file_name() == ".git" {
                continue;
            }
            if kind.is_dir() {
                walk(base, &path, out)?;
            } else if kind.is_file() {
                let rel = path
                    .strip_prefix(base)?
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().to_string())
                    .collect::<Vec<_>>()
                    .join("/");
                out.insert(rel, path);
            }
        }
        Ok(())
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out)?;
    Ok(out)
}

const MIB: u64 = 1024 * 1024;

fn limit(key: &str, default: u64) -> Result<u64> {
    let value = match std::env::var(key) {
        Ok(raw) => raw
            .parse::<u32>()
            .with_context(|| format!("{key} debe ser un entero en MiB"))? as u64,
        Err(std::env::VarError::NotPresent) => default,
        Err(e) => bail!("{key}: {e}"),
    };
    anyhow::ensure!(value > 0, "{key} debe ser mayor que cero");
    Ok(value * MIB)
}

fn quota() -> Result<protocol::PackQuota> {
    Ok(protocol::PackQuota {
        used: 0,
        file_limit: limit("LUM_GITHUB_FILE_MIB", 10)?.min(MAX_FILE_BYTES),
        pack_limit: limit("LUM_GITHUB_PACK_MIB", 30)?,
        oversized: None,
    })
}

fn account(q: &mut protocol::PackQuota, rel: &str, size: u64) {
    let lower = rel.to_ascii_lowercase();
    if rel.starts_with("_jars/") || lower.ends_with(".jar") || lower.ends_with(".zip") {
        q.used += size;
        if size > q.file_limit && q.oversized.is_none() {
            q.oversized = Some(rel.to_owned());
        }
    }
}

fn check(q: &protocol::PackQuota) -> Result<()> {
    let alternative =
        "Podés guardar un archivo o generar un código si el .mrpack no supera 40 MiB.";
    if let Some(name) = &q.oversized {
        bail!(
            "GitHub: {name} supera el límite de {} MiB por archivo. {alternative}",
            q.file_limit / MIB
        );
    }
    if q.used > q.pack_limit {
        bail!(
            "GitHub: los archivos propios superan {} MiB por pack. {alternative}",
            q.pack_limit / MIB
        );
    }
    Ok(())
}

pub(crate) fn pack_quota(dir: &Path) -> Result<protocol::PackQuota> {
    let mut q = quota()?;
    if dir.try_exists()? {
        for (rel, path) in collect_files(dir)? {
            account(&mut q, &rel, path.metadata()?.len());
        }
    }
    Ok(q)
}

pub(crate) fn validate_pack(dir: &Path) -> Result<()> {
    check(&pack_quota(dir)?)
}

#[test]
fn cuota_por_pack_y_reemplazo() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("_jars");
    std::fs::create_dir(&dir).unwrap();
    let write = |name: &str, size| {
        std::fs::File::create(dir.join(name))
            .unwrap()
            .set_len(size)
            .unwrap()
    };
    let limits = quota().unwrap();
    write("a.jar", limits.file_limit);
    assert!(pack_quota(temp.path()).unwrap().oversized.is_none());
    write("a.jar", limits.file_limit + 1);
    assert!(validate_pack(temp.path()).is_err());
    write("a.jar", 1);
    assert_eq!(pack_quota(temp.path()).unwrap().used, 1);
    let mut q = protocol::PackQuota {
        file_limit: 10,
        pack_limit: 30,
        used: 0,
        oversized: None,
    };
    account(&mut q, "mods/externo.pw.toml", 500);
    for name in ["a.jar", "b.jar", "c.zip"] {
        account(&mut q, name, 10);
    }
    assert_eq!(q.used, 30);
    assert!(check(&q).is_ok());
    account(&mut q, "_jars/mods/local.bin", 1);
    assert!(check(&q).is_err());
}

/// Publica la parte de `dir` que indica `upload` y activa Pages. No toca nada más: el
/// repositorio puede tener packs de otras personas que no están en esta máquina.
pub async fn sync_dir(
    repo: &str,
    token: &Secret,
    dir: &Path,
    upload: &Upload<'_>,
) -> Result<SyncReport> {
    let gh = Gh::connect(repo, token)?;
    // 1. Rama por defecto.
    let branch = gh.branch().await?;

    // 2. Commit de partida; un repo vacío se inicializa con `.nojekyll`.
    let head = match upload.parent {
        Some(parent) => parent.to_string(),
        None => match head_commit(&gh, &branch).await? {
            Some(sha) => sha,
            None => {
                let body = json!({"message": "Inicializar repositorio", "content": "Cg==", "branch": branch});
                gh.json(
                    gh.req(reqwest::Method::PUT, "/contents/.nojekyll")
                        .json(&body),
                    "inicializar el repositorio vacío",
                )
                .await?;
                head_commit(&gh, &branch)
                    .await?
                    .context("el repositorio sigue vacío tras inicializarlo")?
            }
        },
    };

    // 3. Árbol remoto. Sin catálogo es un sitio nuevo: se sube entero.
    let (base_tree, remote) = gh.files(&head).await?;
    let new_site = !remote.contains_key("modpacks.json");

    // 4. Diferencias contra la carpeta local. Jekyll ignoraría `_jars`: se fuerza `.nojekyll`
    //    (ruta vacía = contenido sintético "\n").
    let mut files = tokio::task::spawn_blocking({
        let dir = dir.to_path_buf();
        move || collect_files(&dir)
    })
    .await??;
    files
        .entry(NOJEKYLL.to_string())
        .or_insert_with(PathBuf::new);
    files.retain(|path, _| new_site || upload.includes(path));

    let mut report = SyncReport {
        head: head.clone(),
        ..SyncReport::default()
    };
    let mut entries: Vec<Value> = Vec::new();
    let mut to_upload: Vec<(String, PathBuf, String)> = Vec::new();
    let limits = quota()?;
    let mut packs = BTreeMap::new();
    for (rel, path) in &files {
        let bytes = read_for_upload(rel, path).await?;
        if let Some((key, file)) = rel.split_once('/') {
            let q = packs.entry(key).or_insert_with(|| limits.clone());
            account(q, file, bytes.len() as u64);
            check(q).with_context(|| format!("Pack {key} fuera de cuota"))?;
        }
        let sha = git_blob_sha(&bytes);
        if remote.get(rel).is_some_and(|f| f.sha == sha) {
            report.unchanged += 1;
        } else {
            to_upload.push((rel.clone(), path.clone(), sha));
        }
    }

    // 5. Subir blobs nuevos (4 a la vez) y borrar lo que ya no existe.
    let uploads = stream::iter(to_upload)
        .map(|(rel, path, expected)| {
            let gh = &gh;
            async move {
                let bytes = read_for_upload(&rel, &path).await?;
                anyhow::ensure!(
                    git_blob_sha(&bytes) == expected,
                    "{rel} cambió durante la publicación. Volvé a intentarlo."
                );
                let body = json!({
                    "content": base64::engine::general_purpose::STANDARD.encode(&bytes),
                    "encoding": "base64",
                });
                let created = gh
                    .json(
                        gh.req(reqwest::Method::POST, "/git/blobs").json(&body),
                        &format!("subir {rel}"),
                    )
                    .await?;
                let sha = created["sha"].as_str().context("blob sin sha")?.to_string();
                Ok::<_, anyhow::Error>((rel, sha))
            }
        })
        .buffer_unordered(4)
        .collect::<Vec<_>>()
        .await;
    for item in uploads {
        let (rel, sha) = item?;
        entries.push(json!({"path": rel, "mode": "100644", "type": "blob", "sha": sha}));
        report.uploaded += 1;
    }
    let local_paths: BTreeSet<&String> = files.keys().collect();
    for path in remote.keys() {
        if upload.in_pack(path) && !local_paths.contains(path) {
            entries
                .push(json!({"path": path, "mode": "100644", "type": "blob", "sha": Value::Null}));
            report.deleted += 1;
        }
    }

    // 6. Un solo commit con todo.
    if !entries.is_empty() {
        let new_tree = gh
            .json(
                gh.req(reqwest::Method::POST, "/git/trees")
                    .json(&json!({"base_tree": base_tree, "tree": entries})),
                "crear el árbol",
            )
            .await?;
        let tree_sha = new_tree["sha"].as_str().context("árbol sin sha")?;
        if tree_sha != base_tree {
            let created = gh
                .json(
                    gh.req(reqwest::Method::POST, "/git/commits").json(
                        &json!({"message": upload.message, "tree": tree_sha, "parents": [head]}),
                    ),
                    "crear el commit",
                )
                .await?;
            let sha = created["sha"].as_str().context("commit sin sha")?;
            // Sin `force`: si alguien publicó desde `head`, GitHub lo rechaza.
            gh.json(
                gh.req(reqwest::Method::PATCH, &format!("/git/refs/heads/{branch}"))
                    .json(&json!({"sha": sha, "force": false})),
                "actualizar la rama",
            )
            .await
            .map_err(|e| {
                if e.to_string().contains("fast forward") {
                    e.context("otra persona publicó al mismo tiempo; volvé a publicar para incluir sus cambios")
                } else {
                    e
                }
            })?;
            report.head = sha.to_string();
            report.committed = true;
        }
    }

    // 7. Activar Pages (idempotente; si ya está activo GitHub responde 409).
    let pages = gh
        .req(reqwest::Method::POST, "/pages")
        .json(&json!({"source": {"branch": branch, "path": "/"}}))
        .send()
        .await;
    match pages {
        Ok(r) if r.status().is_success() || r.status() == reqwest::StatusCode::CONFLICT => {}
        Ok(r) => tracing::warn!(
            "no pude activar GitHub Pages en {repo}: HTTP {}",
            r.status()
        ),
        Err(e) => tracing::warn!("no pude activar GitHub Pages en {repo}: {e}"),
    }
    Ok(report)
}

/// Contenido a subir de `path`; una ruta vacía es el `.nojekyll` sintético.
async fn read_for_upload(rel: &str, path: &Path) -> Result<Vec<u8>> {
    if path.as_os_str().is_empty() {
        return Ok(b"\n".to_vec());
    }
    let len = tokio::fs::metadata(path).await?.len();
    if len > MAX_FILE_BYTES {
        bail!(
            "'{rel}' pesa {} MB y GitHub no admite archivos de más de 100 MB",
            len / 1_048_576
        );
    }
    Ok(tokio::fs::read(path).await?)
}

async fn head_commit(gh: &Gh, branch: &str) -> Result<Option<String>> {
    let resp = gh
        .req(reqwest::Method::GET, &format!("/git/ref/heads/{branch}"))
        .send()
        .await
        .context("error de red (leer la rama)")?;
    // 404/409: rama inexistente o repositorio vacío.
    if matches!(resp.status().as_u16(), 404 | 409) {
        return Ok(None);
    }
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        bail!(
            "GitHub respondió {status} al leer la rama: {}",
            body["message"].as_str().unwrap_or("sin detalle")
        );
    }
    Ok(body["object"]["sha"].as_str().map(str::to_string))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blob_sha_matches_git_hash_object() {
        // `printf 'hello\n' | git hash-object --stdin`
        assert_eq!(
            git_blob_sha(b"hello\n"),
            "ce013625030ba8dba906f756967f9e9ca394464a"
        );
        assert_eq!(
            git_blob_sha(b""),
            "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391"
        );
    }

    #[test]
    fn una_publicacion_solo_abarca_lo_suyo() {
        let upload = Upload {
            pack: Some("evento"),
            file: "modpacks.json",
            ..Upload::default()
        };
        for path in ["evento/pack.toml", "modpacks.json", "images/evento.png"] {
            assert!(upload.includes(path), "{path}");
        }
        for path in ["evento-2/pack.toml", "otro/pack.toml", "studio.json"] {
            assert!(!upload.includes(path), "{path}");
        }
    }

    #[test]
    fn repo_validation() {
        assert!(validate_repo("Duk3lo/lumineria-packs").is_ok());
        for bad in [
            "", "solo", "a/b/c", "../x", "a/..", "a b/c", "a/", "/b", "a/b;rm",
        ] {
            assert!(validate_repo(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn pages_url_is_lowercase_owner() {
        assert_eq!(
            pages_url("Duk3lo/lumineria-packs"),
            "https://duk3lo.github.io/lumineria-packs"
        );
    }

    #[test]
    fn secret_never_shows_in_debug() {
        assert_eq!(format!("{:?}", Secret("ghp_abc".into())), "Secret(***)");
    }

    #[test]
    fn collect_files_uses_forward_slashes_and_skips_git() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("a/b")).unwrap();
        std::fs::create_dir_all(tmp.path().join(".git")).unwrap();
        std::fs::write(tmp.path().join("a/b/x.toml"), b"x").unwrap();
        std::fs::write(tmp.path().join(".git/HEAD"), b"x").unwrap();
        let files = collect_files(tmp.path()).unwrap();
        assert_eq!(files.keys().collect::<Vec<_>>(), ["a/b/x.toml"]);
    }

    #[test]
    fn token_roundtrip_and_clear() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(load_token(tmp.path()).is_none());
        save_token(tmp.path(), "  ghp_abc \n").unwrap();
        assert_eq!(load_token(tmp.path()), Some(Secret("ghp_abc".into())));
        clear_token(tmp.path());
        assert!(load_token(tmp.path()).is_none());
    }

    #[test]
    fn solo_se_renueva_una_sesion_existente() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        assert!(!renew_token(root, "ghu_nuevo").unwrap(), "no había sesión");
        save_token(root, "github_pat_mio").unwrap();
        assert!(!renew_token(root, "ghu_nuevo").unwrap(), "token manual");
        assert_eq!(load_token(root), Some(Secret("github_pat_mio".into())));
        save_token(root, "ghu_viejo").unwrap();
        assert!(!renew_token(root, "ghu_x\ny").unwrap());
        assert!(renew_token(root, "ghu_nuevo").unwrap());
        assert_eq!(load_token(root), Some(Secret("ghu_nuevo".into())));
    }
}
