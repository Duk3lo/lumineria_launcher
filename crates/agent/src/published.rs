//! Trae a esta máquina lo publicado en GitHub y lo junta con el trabajo local.
//!
//! De cada pack se recuerda cómo estaba la última vez que coincidió con lo publicado
//! (`publicado.json`). Con eso se sabe, archivo a archivo, quién cambió qué: lo que
//! cambió otra persona se trae y lo que cambió esta máquina se conserva.

use crate::api::utils::{ensure_within, safe_join, EnvFile};
use crate::docker::discovery::sanitize_container_name;
use crate::github::{collect_files, git_blob_sha, Gh, RemoteFile, RemoteFiles, Secret};
use crate::installer::config;
use crate::installer::packwiz_db::{is_client_loader, read_catalog, Catalog, ModpackEntry};
use crate::publication::{self, Record};
use crate::publisher::PublishTarget;
use crate::trash::Trash;
use anyhow::{ensure, Context, Result};
use futures_util::{stream, StreamExt, TryStreamExt};
use protocol::{RuntimeKind, ServerConfigParams, TrashKind};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use tokio::sync::{Mutex, MutexGuard};

const STATE_FILE: &str = ".sincronizacion.json";
const DATABASE: &str = "lumineria_database";
/// Carpetas del agente que no pueden ser un pack.
const RESERVED: &[&str] = &[DATABASE, "lumineria_packwiz", "public", "images", "puentes"];

static LOCK: Mutex<()> = Mutex::const_new(());

/// Publicar y sincronizar escriben el mismo catálogo: se hace una cosa a la vez.
pub async fn lock() -> MutexGuard<'static, ()> {
    LOCK.lock().await
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    repo: String,
    head: String,
    /// Revisión sobre la que se publicó `head`: GitHub puede tardar en dejar de darla.
    #[serde(default)]
    previous: String,
    #[serde(default)]
    studio: String,
    /// Packs que ya se trajeron: si se borran aquí, no vuelven solos.
    #[serde(default)]
    known: BTreeSet<String>,
    /// Quedó algo por traer aunque `head` no cambie.
    #[serde(default)]
    retry: bool,
}

impl State {
    fn load(root: &Path, repo: &str) -> Self {
        std::fs::read_to_string(root.join(STATE_FILE))
            .ok()
            .and_then(|text| serde_json::from_str::<Self>(&text).ok())
            .filter(|state| state.repo == repo)
            .unwrap_or_else(|| Self {
                repo: repo.to_string(),
                ..Self::default()
            })
    }

    fn save(&self, root: &Path) -> Result<()> {
        write_atomic(&root.join(STATE_FILE), &serde_json::to_vec(self)?)
    }
}

/// Archivos de un pack: ruta dentro del pack → identificador del contenido.
type Files = BTreeMap<String, String>;

/// Cómo estaba un pack la última vez que coincidió con lo publicado.
#[derive(Debug, Serialize, Deserialize)]
pub struct Base {
    repo: String,
    tree: String,
    files: Files,
    entry: ModpackEntry,
}

impl Base {
    fn load(server_dir: &Path, repo: &str) -> Option<Self> {
        let text = std::fs::read_to_string(server_dir.join(publication::BASE_FILE)).ok()?;
        serde_json::from_str::<Self>(&text)
            .ok()
            .filter(|base| base.repo == repo)
    }

    fn save(&self, server_dir: &Path) -> Result<()> {
        write_atomic(
            &server_dir.join(publication::BASE_FILE),
            &serde_json::to_vec(self)?,
        )
    }
}

#[derive(Debug, Default)]
pub struct Report {
    /// Revisión de la que debe partir la siguiente publicación.
    pub head: Option<String>,
    pub changes: Vec<String>,
    pub warnings: Vec<String>,
    /// Carpetas `packwiz` con cambios de ambos lados: hay que regenerar su índice.
    pub refresh: Vec<PathBuf>,
    /// Packs con archivos cambiados a la vez aquí y en lo publicado.
    pub conflicts: Vec<String>,
}

#[derive(Default)]
pub struct Options<'a> {
    /// Proyecto que está publicando quien llama: se actualiza aunque esté ocupado.
    pub own: Option<&'a str>,
    /// Trae también los packs que se borraron de esta máquina.
    pub restore: bool,
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("ruta sin carpeta")?;
    std::fs::create_dir_all(parent)?;
    let temp = tempfile::NamedTempFile::new_in(parent)?;
    std::fs::write(temp.path(), bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(temp.path(), std::fs::Permissions::from_mode(0o644))?;
    }
    temp.persist(path)
        .with_context(|| format!("no pude escribir {}", path.display()))?;
    Ok(())
}

/// Identificador de `pack.toml` sin el hash del índice, que cambia en cada `refresh`.
fn manifest_id(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let lines: Vec<_> = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("hash ="))
        .collect();
    git_blob_sha(lines.join("\n").as_bytes())
}

/// Quita lo que packwiz regenera, para comparar solo lo que cambia una persona.
fn comparable(raw: &Files, manifest: &[u8]) -> Files {
    let mut files = raw.clone();
    files.remove("index.toml");
    if let Some(id) = files.get_mut("pack.toml") {
        *id = manifest_id(manifest);
    }
    files
}

fn tree_id(raw: &Files) -> String {
    let text: String = raw.iter().map(|(p, sha)| format!("{p}\0{sha}\n")).collect();
    git_blob_sha(text.as_bytes())
}

/// Archivos locales de un pack: tal cual y comparables.
async fn local_files(pack_dir: &Path) -> Result<(Files, Files)> {
    let dir = pack_dir.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let mut raw = Files::new();
        if dir.is_dir() {
            for (rel, path) in collect_files(&dir)? {
                raw.insert(rel, git_blob_sha(&std::fs::read(path)?));
            }
        }
        let manifest = std::fs::read(dir.join("pack.toml")).unwrap_or_default();
        let files = comparable(&raw, &manifest);
        Ok((raw, files))
    })
    .await?
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Plan {
    /// Se escriben con lo publicado.
    take: Vec<String>,
    /// Se borran: otra persona los quitó.
    remove: Vec<String>,
    /// De `take`, los que también habían cambiado aquí.
    conflicts: Vec<String>,
    /// Quedan cambios locales sin publicar.
    mine: bool,
}

fn plan(base: &Files, local: &Files, remote: &Files) -> Plan {
    let mut plan = Plan::default();
    let paths: BTreeSet<_> = base
        .keys()
        .chain(local.keys())
        .chain(remote.keys())
        .collect();
    for path in paths {
        let (b, l, r) = (base.get(path), local.get(path), remote.get(path));
        if l == r {
            continue;
        }
        // Lo que se cambió aquí y se quitó allí también se conserva.
        if r == b || (l != b && r.is_none()) {
            plan.mine = true;
            continue;
        }
        if r.is_none() {
            plan.remove.push(path.clone());
            continue;
        }
        if l != b && l.is_some() {
            plan.conflicts.push(path.clone());
        }
        plan.take.push(path.clone());
    }
    plan
}

/// Rutas que se pueden escribir en cualquier sistema sin salir del pack.
fn safe_path(rel: &str) -> bool {
    !rel.is_empty()
        && rel.len() <= 512
        && !rel.contains(['\\', ':'])
        && !rel.chars().any(char::is_control)
        && rel
            .split('/')
            .all(|part| !matches!(part, "" | "." | ".." | ".git"))
}

/// Lo que `server.env` guarda de una entrada del catálogo.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Meta {
    title: String,
    loader: String,
    mc_version: String,
    build: String,
}

impl Meta {
    fn from_entry(entry: &ModpackEntry) -> Result<Self> {
        let loader = entry.loader_name.to_lowercase();
        ensure!(is_client_loader(&loader), "su loader no es compatible");
        let mc_version = entry.mc_version.clone();
        let prefix = match loader.as_str() {
            "forge" => format!("{mc_version}-forge-"),
            other => format!("{other}-"),
        };
        let build = entry
            .version_id
            .strip_prefix(&prefix)
            .filter(|b| *b != "desconocida")
            .unwrap_or_default()
            .to_string();
        for text in [&mc_version, &build] {
            ensure!(
                text.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+')),
                "su versión no es válida"
            );
        }
        Ok(Self {
            title: entry
                .title
                .chars()
                .filter(|c| !c.is_control() && *c != '"')
                .collect(),
            loader,
            mc_version,
            build,
        })
    }

    fn from_env(env: &EnvFile) -> Self {
        let get = |key| env.get(key).unwrap_or_default().to_string();
        let mc_version = get("MC_VERSION");
        let build = get("ENGINE_BUILD");
        Self {
            title: get("SERVER_NAME"),
            loader: get("SERVER_TYPE").to_lowercase(),
            build: build
                .strip_prefix(&format!("{mc_version}-"))
                .unwrap_or(&build)
                .to_string(),
            mc_version,
        }
    }

    /// Los instaladores de Forge llevan la versión de Minecraft delante.
    fn engine_build(&self) -> String {
        if self.loader == "forge" && !self.build.is_empty() {
            format!("{}-{}", self.mc_version, self.build)
        } else {
            self.build.clone()
        }
    }

    async fn write(&self, server_dir: &Path) -> Result<()> {
        for (key, value) in [
            ("SERVER_NAME", &self.title),
            ("SERVER_TYPE", &self.loader),
            ("MC_VERSION", &self.mc_version),
            ("ENGINE_BUILD", &self.engine_build()),
        ] {
            config::update_env_key(server_dir, key, value).await?;
        }
        Ok(())
    }
}

/// Proyecto de esta máquina que corresponde al pack publicado `key`.
fn find_project(root: &Path, key: &str) -> Option<PathBuf> {
    let mut dirs: Vec<_> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .filter(|dir| dir.join("server.env").is_file())
        .collect();
    dirs.sort();
    let recorded = |dir: &PathBuf| Record::read(dir).map(|r| r.key);
    dirs.iter()
        .find(|dir| recorded(dir).as_deref() == Some(key))
        .or_else(|| {
            dirs.iter()
                .find(|dir| dir.ends_with(key) && recorded(dir).is_none())
        })
        .cloned()
}

/// Un pack tal como está publicado.
struct Remote<'a> {
    gh: &'a Gh,
    key: &'a str,
    entry: &'a ModpackEntry,
    blobs: BTreeMap<String, RemoteFile>,
    raw: Files,
    files: Files,
}

impl<'a> Remote<'a> {
    fn blobs(files: &RemoteFiles, key: &str) -> BTreeMap<String, RemoteFile> {
        let prefix = format!("{key}/");
        files
            .iter()
            .filter_map(|(path, file)| Some((path.strip_prefix(&prefix)?.into(), file.clone())))
            .collect()
    }

    async fn open(
        gh: &'a Gh,
        key: &'a str,
        entry: &'a ModpackEntry,
        blobs: BTreeMap<String, RemoteFile>,
        raw: Files,
    ) -> Result<Self> {
        for path in blobs.keys() {
            ensure!(safe_path(path), "tiene una ruta no permitida: {path}");
        }
        let manifest = gh
            .download(blobs.get("pack.toml").context("no tiene pack.toml")?)
            .await?;
        let files = comparable(&raw, &manifest);
        Ok(Self {
            gh,
            key,
            entry,
            blobs,
            raw,
            files,
        })
    }

    async fn download(&self, paths: &BTreeSet<String>) -> Result<Vec<(String, Vec<u8>)>> {
        let wanted: Vec<(String, RemoteFile)> = paths
            .iter()
            .filter_map(|path| Some((path.clone(), self.blobs.get(path)?.clone())))
            .collect();
        stream::iter(wanted)
            .map(|(path, file)| async move {
                let bytes = self.gh.download(&file).await;
                let bytes = bytes.with_context(|| path.clone())?;
                Ok((path, bytes))
            })
            .buffer_unordered(6)
            .try_collect()
            .await
    }

    fn base(&self, repo: &str) -> Base {
        Base {
            repo: repo.to_string(),
            tree: tree_id(&self.raw),
            files: self.files.clone(),
            entry: self.entry.clone(),
        }
    }

    /// Crea un proyecto «Solo pack». Hasta el final no aparece nada en `root`.
    async fn create(&self, root: &Path, repo: &str) -> Result<()> {
        let dest = root.join(self.key);
        ensure!(
            tokio::fs::symlink_metadata(&dest).await.is_err(),
            "ya hay otra carpeta con ese nombre en esta máquina"
        );
        let meta = Meta::from_entry(self.entry)?;
        let files = self.download(&self.blobs.keys().cloned().collect()).await?;
        let temp = tempfile::Builder::new().prefix(".tmp-").tempdir_in(root)?;
        let dir = temp.path().join("pack");
        let pack_dir = dir.join("packwiz");
        for (rel, bytes) in files {
            write_atomic(&safe_join(&pack_dir, &rel)?, &bytes)?;
        }
        let params = ServerConfigParams {
            source_pack: None,
            display_name: meta.title.clone(),
            server_type: meta.loader.clone(),
            mc_version: meta.mc_version.clone(),
            loader_version: Some(meta.engine_build()),
            port: 25565,
            min_ram: "2G".into(),
            max_ram: "4G".into(),
            online_mode: true,
            enforce_secure_profile: true,
            runtime: RuntimeKind::PackOnly,
        };
        config::write_server_env(&dir, &params).await?;
        config::update_env_key(&dir, "ENGINE_BUILD", &meta.engine_build()).await?;
        // El pack ya trae lo que decidió quien lo publicó.
        std::fs::write(dir.join(".defaults_aplicados"), "")?;
        publication::save_brand(&dir, self.entry.studio.as_ref())?;
        Record::new(self.key, &pack_dir).save(&dir)?;
        self.base(repo).save(&dir)?;
        tokio::fs::rename(&dir, &dest).await?;
        Ok(())
    }

    /// Junta lo publicado con el proyecto `dir`.
    async fn merge(&self, root: &Path, dir: &Path, repo: &str, report: &mut Report) -> Result<()> {
        let id = dir
            .file_name()
            .and_then(|n| n.to_str())
            .context("carpeta sin nombre")?;
        let pack_dir = dir.join("packwiz");
        let base = Base::load(dir, repo);
        let (local_raw, local) = local_files(&pack_dir).await?;
        // Sin referencia no se sabe quién cambió qué: se conserva lo de esta máquina.
        let plan = plan(
            base.as_ref().map_or(&self.files, |b| &b.files),
            &local,
            &self.files,
        );
        let mut wanted: BTreeSet<String> = plan.take.iter().cloned().collect();
        if !plan.mine {
            for generated in ["pack.toml", "index.toml"] {
                if self.raw.get(generated) != local_raw.get(generated) {
                    wanted.insert(generated.to_string());
                }
            }
        }
        let downloaded = self.download(&wanted).await?;
        ensure!(
            local_files(&pack_dir).await?.0 == local_raw,
            "se estaba modificando"
        );
        std::fs::create_dir_all(&pack_dir)?;
        let trash = Trash::new(root);
        for rel in &plan.conflicts {
            let path = safe_join(&pack_dir, rel)?;
            let mine = tokio::fs::read(&path).await?;
            trash
                .put_bytes(&path, &mine, TrashKind::File, Some(id))
                .await?;
        }
        for (rel, bytes) in downloaded {
            let path = safe_join(&pack_dir, &rel)?;
            ensure_within(dir, &path).await?;
            write_atomic(&path, &bytes)?;
        }
        for rel in &plan.remove {
            let path = safe_join(&pack_dir, rel)?;
            ensure_within(dir, &path).await?;
            tokio::fs::remove_file(&path).await?;
        }

        let mut changed = !plan.take.is_empty() || !plan.remove.is_empty();
        changed |= self.merge_meta(dir, id, base.as_ref(), report).await?;
        if plan.mine {
            if changed {
                report.refresh.push(pack_dir);
            }
            if base.is_none() {
                report.warnings.push(format!(
                    "{id} es distinto de lo publicado; se conserva la copia de esta máquina"
                ));
            }
        } else {
            Record::new(self.key, &pack_dir).save(dir)?;
        }
        self.base(repo).save(dir)?;
        if changed {
            report.changes.push(format!("{id} actualizado"));
        }
        if !plan.conflicts.is_empty() {
            report.conflicts.push(id.to_string());
            report.warnings.push(format!(
                "{id}: otra persona cambió lo mismo que vos ({}). Queda lo publicado; tu versión está en la papelera",
                plan.conflicts.join(", ")
            ));
        }
        Ok(())
    }

    /// Título, versiones y marca. Devuelve si cambió algo.
    async fn merge_meta(
        &self,
        dir: &Path,
        id: &str,
        base: Option<&Base>,
        report: &mut Report,
    ) -> Result<bool> {
        let Some(base) = base else {
            return Ok(false);
        };
        let mut changed = false;
        let brand = publication::read_brand(dir);
        if self.entry.studio != base.entry.studio && brand == base.entry.studio {
            publication::save_brand(dir, self.entry.studio.as_ref())?;
            changed = true;
        }
        let meta = Meta::from_entry(self.entry)?;
        let before = Meta::from_entry(&base.entry)?;
        let env = EnvFile::parse(&tokio::fs::read_to_string(dir.join("server.env")).await?);
        let local = Meta::from_env(&env);
        if meta == before || local == meta {
            return Ok(changed);
        }
        if env.get("RUNTIME") != Some("pack_only") {
            // Cambiarlo aquí sin reinstalar el servidor lo dejaría roto.
            report.warnings.push(format!(
                "{id}: lo publicado usa ahora Minecraft {} y {} {}; actualizá el servidor antes de publicar",
                meta.mc_version, self.entry.loader_name, meta.build
            ));
        } else if local == before {
            meta.write(dir).await?;
            changed = true;
        }
        Ok(changed)
    }
}

fn github(target: &PublishTarget) -> Option<(&str, &Secret)> {
    match target {
        PublishTarget::Github { repo, token, .. } => Some((repo, token)),
        _ => None,
    }
}

/// Trae lo publicado. Hay que tener [`lock`]. Con un destino que no es GitHub no hace nada.
pub async fn pull(
    root: &Path,
    busy: &Mutex<HashSet<String>>,
    target: &PublishTarget,
    options: Options<'_>,
) -> Result<Report> {
    let mut report = Report::default();
    let Some((repo, token)) = github(target) else {
        return Ok(report);
    };
    let gh = Gh::connect(repo, token)?;
    let mut state = State::load(root, repo);
    let Some(mut head) = gh.head().await? else {
        return Ok(report);
    };
    if head == state.previous {
        head = state.head.clone();
    }
    report.head = Some(head.clone());
    if head == state.head && !state.retry && !options.restore {
        return Ok(report);
    }
    let (_, files) = gh.files(&head).await?;
    state.retry = false;

    let database = root.join(DATABASE);
    if let Some(file) = files.get("studio.json").filter(|f| f.sha != state.studio) {
        let path = database.join("studio.json");
        let current = std::fs::read(&path).ok().map(|b| git_blob_sha(&b));
        if current.as_ref() != Some(&file.sha) {
            write_atomic(&path, &gh.download(file).await?)?;
            report.changes.push("marca del estudio actualizada".into());
        }
        state.studio = file.sha.clone();
    }
    // Sin catálogo es un sitio nuevo: lo local se subirá con la primera publicación.
    if let Some(file) = files.get("modpacks.json") {
        let bytes = gh.download(file).await?;
        let catalog: Catalog = serde_json::from_slice(&bytes).context(
            "el catálogo publicado no es compatible con esta versión; actualizá el manager",
        )?;
        pull_images(&gh, &database, &files).await?;
        write_atomic(&database.join("modpacks.json"), &bytes)?;
        let mut keys: Vec<_> = catalog.keys().collect();
        keys.sort();
        for key in keys {
            let outcome = pull_pack(
                (root, repo, busy),
                &gh,
                (key, &catalog[key]),
                &files,
                &options,
                &mut state,
                &mut report,
            )
            .await;
            if let Err(e) = outcome {
                state.retry = true;
                report.warnings.push(format!("No pude traer {key}: {e:#}"));
            }
        }
        for key in state.known.clone() {
            if !catalog.contains_key(&key) {
                state.known.remove(&key);
                if let Some(dir) = find_project(root, &key) {
                    publication::forget(&dir, &key);
                    report.changes.push(format!(
                        "{key} se retiró de lo publicado; tu copia sigue aquí"
                    ));
                }
            }
        }
    }
    if head != state.head {
        state.previous.clear();
        state.head = head;
    }
    state.save(root)?;
    Ok(report)
}

async fn pull_pack(
    (root, repo, busy): (&Path, &str, &Mutex<HashSet<String>>),
    gh: &Gh,
    (key, entry): (&str, &ModpackEntry),
    files: &RemoteFiles,
    options: &Options<'_>,
    state: &mut State,
    report: &mut Report,
) -> Result<()> {
    ensure!(
        sanitize_container_name(key) == key && !RESERVED.contains(&key),
        "su nombre no es válido"
    );
    let project = find_project(root, key);
    if project.is_none() && state.known.contains(key) && !options.restore {
        return Ok(());
    }
    let blobs = Remote::blobs(files, key);
    let raw: Files = blobs
        .iter()
        .map(|(p, f)| (p.clone(), f.sha.clone()))
        .collect();
    let Some(dir) = project else {
        Remote::open(gh, key, entry, blobs, raw)
            .await?
            .create(root, repo)
            .await?;
        state.known.insert(key.to_string());
        report.changes.push(format!("{key} añadido"));
        return Ok(());
    };
    let same = Base::load(&dir, repo).is_some_and(|base| {
        base.tree == tree_id(&raw)
            && serde_json::to_value(&base.entry).ok() == serde_json::to_value(entry).ok()
    });
    if !same {
        let id = dir.file_name().and_then(|n| n.to_str());
        if id != options.own
            && id.is_some_and(|id| busy.try_lock().map_or(true, |b| b.contains(id)))
        {
            // Hay una operación en marcha sobre él: queda para la próxima.
            state.retry = true;
            return Ok(());
        }
        Remote::open(gh, key, entry, blobs, raw)
            .await?
            .merge(root, &dir, repo, report)
            .await?;
    }
    state.known.insert(key.to_string());
    Ok(())
}

async fn pull_images(gh: &Gh, database: &Path, files: &RemoteFiles) -> Result<()> {
    for (path, file) in files {
        let Some(name) = path.strip_prefix("images/") else {
            continue;
        };
        if !safe_path(name) || name.contains('/') {
            continue;
        }
        let dest = database.join("images").join(name);
        let current = tokio::fs::read(&dest).await.ok();
        if current.is_none_or(|bytes| git_blob_sha(&bytes) != file.sha) {
            write_atomic(&dest, &gh.download(file).await?)?;
        }
    }
    Ok(())
}

/// Igual que [`pull`], y regenera el índice de los packs con cambios de ambos lados.
pub async fn sync(
    root: &Path,
    busy: &Mutex<HashSet<String>>,
    target: &PublishTarget,
    options: Options<'_>,
) -> Result<Report> {
    let mut report = pull(root, busy, target, options).await?;
    for pack_dir in std::mem::take(&mut report.refresh) {
        if let Err(e) = crate::system::packwiz::refresh(&pack_dir).await {
            report.warnings.push(format!(
                "No pude regenerar el índice de {}: {e}",
                pack_dir.display()
            ));
        }
    }
    Ok(report)
}

/// Contenido de un pack en el momento de publicarlo.
pub struct Snapshot {
    tree: String,
    files: Files,
}

pub async fn snapshot(pack_dir: &Path) -> Result<Snapshot> {
    let (raw, files) = local_files(pack_dir).await?;
    Ok(Snapshot {
        tree: tree_id(&raw),
        files,
    })
}

/// Qué acaba de publicar esta máquina.
pub enum Done<'a> {
    Pack {
        server_dir: &'a Path,
        key: &'a str,
        snapshot: Snapshot,
    },
    Removed(&'a str),
    Catalog,
    Studio,
}

/// Anota una publicación propia, que dejó el repositorio en la revisión `head`.
pub fn published(
    root: &Path,
    target: &PublishTarget,
    head: Option<String>,
    done: Done<'_>,
) -> Result<()> {
    let (Some((repo, _)), Some(head)) = (github(target), head) else {
        return Ok(());
    };
    let database = root.join(DATABASE);
    let mut state = State::load(root, repo);
    if head != state.head {
        state.previous = std::mem::replace(&mut state.head, head);
    }
    match done {
        Done::Pack {
            server_dir,
            key,
            snapshot,
        } => {
            let entry = read_catalog(&database)
                .get(key)
                .context("el pack no está en el catálogo")?
                .clone();
            Base {
                repo: repo.to_string(),
                tree: snapshot.tree,
                files: snapshot.files,
                entry,
            }
            .save(server_dir)?;
            state.known.insert(key.to_string());
        }
        Done::Removed(key) => {
            state.known.remove(key);
        }
        Done::Studio => state.studio = git_blob_sha(&std::fs::read(database.join("studio.json"))?),
        Done::Catalog => {}
    }
    state.save(root)
}

/// Otro proyecto de esta máquina que ya es el dueño de `key`.
pub fn other_owner(root: &Path, server_dir: &Path, key: &str) -> Option<String> {
    if Record::read(server_dir).is_some_and(|r| r.key == key) {
        return None;
    }
    let owner = find_project(root, key).filter(|dir| dir != server_dir)?;
    read_catalog(&root.join(DATABASE))
        .contains_key(key)
        .then(|| {
            owner
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        })
}

/// Falló una publicación: el catálogo local puede no ser el publicado y hay que releerlo.
pub fn failed(root: &Path, target: &PublishTarget) {
    if let Some((repo, _)) = github(target) {
        let mut state = State::load(root, repo);
        state.retry = true;
        if let Err(e) = state.save(root) {
            tracing::warn!("no pude anotar la sincronización pendiente: {e:#}");
        }
    }
}

#[cfg(test)]
mod tests;
