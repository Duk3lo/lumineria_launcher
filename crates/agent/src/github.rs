//! Publicación en GitHub Pages sin `git` ni servidor propio: sube una carpeta a un
//! repositorio con la API Git (un único commit raíz con todo el sitio; el historial no crece).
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
/// La API de blobs admite hasta 100 MB; se deja margen.
const MAX_FILE_BYTES: u64 = 95 * 1024 * 1024;
/// Archivos del repo que el espejo nunca borra.
const KEEP: &[&str] = &["README.md", "LICENSE"];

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
fn git_blob_sha(bytes: &[u8]) -> String {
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
}

struct Gh {
    client: reqwest::Client,
    repo: String,
    token: String,
}

impl Gh {
    fn req(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("{API}/repos/{}{path}", self.repo))
            .bearer_auth(&self.token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .header("User-Agent", UA)
    }

    /// Llama y devuelve el JSON; con error HTTP incluye el mensaje de GitHub.
    async fn json(&self, rb: reqwest::RequestBuilder, what: &str) -> Result<Value> {
        let resp = rb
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
fn collect_files(dir: &Path) -> Result<BTreeMap<String, PathBuf>> {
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

/// Commit raíz (sin padres): cada publicación sustituye a la anterior y el historial
/// del repo de la web se queda en un solo commit. Por eso la rama se mueve con `force`.
fn commit_body(message: &str, tree_sha: &str) -> Value {
    json!({"message": message, "tree": tree_sha, "parents": []})
}

/// Deja el repo igual que `dir` (un único commit con todo el sitio) y activa Pages.
pub async fn sync_dir(repo: &str, token: &Secret, dir: &Path, message: &str) -> Result<SyncReport> {
    validate_repo(repo).map_err(anyhow::Error::msg)?;
    let gh = Gh {
        client: reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(120))
            .build()
            .context("no pude construir el cliente HTTP")?,
        repo: repo.to_string(),
        token: token.0.clone(),
    };

    // 1. Repo y rama por defecto (ahí se publica Pages).
    let info = gh
        .json(gh.req(reqwest::Method::GET, ""), "consultar el repositorio")
        .await
        .context("¿existe el repositorio y el token tiene acceso de escritura (Contents)?")?;
    let branch = info["default_branch"]
        .as_str()
        .unwrap_or("main")
        .to_string();

    // 2. Commit actual; un repo vacío se inicializa con `.nojekyll`.
    let head = match head_commit(&gh, &branch).await? {
        Some(sha) => sha,
        None => {
            let body =
                json!({"message": "Inicializar repositorio", "content": "Cg==", "branch": branch});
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
    };
    let commit = gh
        .json(
            gh.req(reqwest::Method::GET, &format!("/git/commits/{head}")),
            "leer el commit",
        )
        .await?;
    let base_tree = commit["tree"]["sha"]
        .as_str()
        .context("commit sin árbol")?
        .to_string();

    // 3. Árbol remoto: ruta -> sha del blob.
    let tree = gh
        .json(
            gh.req(
                reqwest::Method::GET,
                &format!("/git/trees/{base_tree}?recursive=1"),
            ),
            "leer el árbol",
        )
        .await?;
    if tree["truncated"].as_bool() == Some(true) {
        bail!("El repositorio es demasiado grande para sincronizarlo por la API");
    }
    let remote: BTreeMap<String, String> = tree["tree"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter(|i| i["type"] == "blob")
                .filter_map(|i| {
                    Some((
                        i["path"].as_str()?.to_string(),
                        i["sha"].as_str()?.to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();

    // 4. Diferencias contra la carpeta local. Jekyll ignoraría `_jars`: se fuerza `.nojekyll`
    //    (ruta vacía = contenido sintético "\n").
    let mut files = tokio::task::spawn_blocking({
        let dir = dir.to_path_buf();
        move || collect_files(&dir)
    })
    .await??;
    files
        .entry(".nojekyll".to_string())
        .or_insert_with(PathBuf::new);

    let mut report = SyncReport::default();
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
        if remote.get(rel) == Some(&sha) {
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
        let protected = KEEP.contains(&path.as_str()) || path.starts_with(".github/");
        if !local_paths.contains(path) && !protected {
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
                    gh.req(reqwest::Method::POST, "/git/commits")
                        .json(&commit_body(message, tree_sha)),
                    "crear el commit",
                )
                .await?;
            let sha = created["sha"].as_str().context("commit sin sha")?;
            gh.json(
                gh.req(reqwest::Method::PATCH, &format!("/git/refs/heads/{branch}"))
                    .json(&json!({"sha": sha, "force": true})),
                "actualizar la rama",
            )
            .await?;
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
    #[test]
    fn el_commit_no_tiene_padres() {
        let body = super::commit_body("Publicar x", "abc");
        assert_eq!(body["parents"], serde_json::json!([]));
        assert_eq!(body["tree"], "abc");
    }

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
}
