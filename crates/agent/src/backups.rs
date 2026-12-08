//! Copias de seguridad de los mundos: `<root>/.backups/<id>/<nombre>.tar.gz`,
//! fuera de la carpeta del servidor y de lo que se publica por HTTP. Todo es
//! E/S bloqueante: desde código async va en `spawn_blocking`.

use crate::api::utils::EnvFile;
use crate::error::AgentError;
use crate::trash::{iso_from_unix, unix_now, TrashError};
use crate::validation::{validate_backup_name, validate_server_id};
use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use protocol::{BackupInfo, ServerStatus};
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, ErrorKind};
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const BACKUPS_DIR: &str = ".backups";
const EXTENSION: &str = ".tar.gz";

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error("apaga el servidor: las copias de mundos solo se crean y restauran con él apagado")]
    NotStopped,
    #[error("este servidor es un proxy (Velocity): no tiene mundo que copiar")]
    Proxy,
    #[error("no encontré el mundo '{0}'. Arranca el servidor al menos una vez para generarlo")]
    NoWorld(String),
    #[error("el servidor '{0}' no existe")]
    ServerMissing(String),
    #[error(
        "level-name no válido en server.properties: '{0}' (debe ser el nombre de una carpeta)"
    )]
    LevelName(String),
    #[error("ya existe una copia llamada '{0}'")]
    AlreadyExists(String),
    #[error("no hay ninguna copia llamada '{0}'")]
    NotFound(String),
    #[error("'{0}' es un enlace simbólico o un archivo especial: no se puede copiar el mundo")]
    SpecialFile(String),
    #[error("copia rechazada: {0}")]
    BadArchive(String),
    #[error("la carpeta de copias quedaría publicada por HTTP: cambia --web-root")]
    Published,
    #[error("no pude deshacer el cambio a medias; los mundos originales están en '{0}'")]
    Rollback(String),
    #[error("{0}")]
    Invalid(#[from] AgentError),
    #[error("{0}")]
    Runtime(#[from] crate::runtime::RuntimeError),
    #[error("{0}")]
    Trash(#[from] TrashError),
    #[error("la tarea de copia falló: {0}")]
    Task(#[from] tokio::task::JoinError),
    #[error("copias: {context}: {source}")]
    Io { context: String, source: io::Error },
}

fn io_error(context: impl Into<String>) -> impl FnOnce(io::Error) -> BackupError {
    let context = context.into();
    move |source| BackupError::Io { context, source }
}

/// Solo un servidor sin proceso en marcha tiene el mundo consistente en disco.
pub fn ensure_stopped(status: ServerStatus) -> Result<(), BackupError> {
    match status {
        ServerStatus::Stopped | ServerStatus::Missing => Ok(()),
        ServerStatus::Running | ServerStatus::Restarting | ServerStatus::Unknown => {
            Err(BackupError::NotStopped)
        }
    }
}

/// Las copias de un servidor.
#[derive(Debug)]
pub struct Backups {
    id: String,
    server: PathBuf,
    dir: PathBuf,
}

impl Backups {
    pub fn new(root: &Path, web_root: &Path, id: &str) -> Result<Self, BackupError> {
        validate_server_id(id)?;
        let dir = root.join(BACKUPS_DIR).join(id);
        if dir.starts_with(web_root) {
            return Err(BackupError::Published);
        }
        Ok(Self {
            id: id.to_string(),
            server: root.join(id),
            dir,
        })
    }

    fn path(&self, name: &str) -> Result<PathBuf, BackupError> {
        validate_backup_name(name)?;
        Ok(self.dir.join(format!("{name}{EXTENSION}")))
    }

    /// Ruta de una copia que existe.
    pub fn existing(&self, name: &str) -> Result<PathBuf, BackupError> {
        let path = self.path(name)?;
        if !exists(&path)? {
            return Err(BackupError::NotFound(name.to_string()));
        }
        Ok(path)
    }

    /// Las copias terminadas, las más recientes primero.
    pub fn list(&self) -> Result<Vec<BackupInfo>, BackupError> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(io_error("no pude leer las copias")(e)),
        };
        let mut backups = Vec::new();
        for entry in entries {
            let entry = entry.map_err(io_error("no pude leer las copias"))?;
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str().and_then(|n| n.strip_suffix(EXTENSION)) else {
                continue;
            };
            // `metadata` de la entrada no sigue enlaces.
            let meta = entry
                .metadata()
                .map_err(io_error(format!("no pude leer '{name}'")))?;
            if validate_backup_name(name).is_err() || !meta.is_file() {
                continue;
            }
            let created = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            backups.push(BackupInfo {
                name: name.to_string(),
                size_bytes: meta.len(),
                created_at: iso_from_unix(created),
            });
        }
        backups.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.name.cmp(&a.name)));
        Ok(backups)
    }

    /// Carpetas de mundo del servidor (existan o no): el principal, nether y end.
    fn world_names(&self) -> Result<[String; 3], BackupError> {
        if !self.server.is_dir() {
            return Err(BackupError::ServerMissing(self.id.clone()));
        }
        let env = read_optional(&self.server.join("server.env"))?;
        if EnvFile::parse(&env).get("SERVER_TYPE") == Some("velocity") {
            return Err(BackupError::Proxy);
        }
        let level = level_name(&self.server)?;
        Ok([
            level.clone(),
            format!("{level}_nether"),
            format!("{level}_the_end"),
        ])
    }

    /// Crea la copia `name`. El servidor debe estar apagado.
    pub fn create(&self, name: &str) -> Result<(), BackupError> {
        let target = self.path(name)?;
        if exists(&target)? {
            return Err(BackupError::AlreadyExists(name.to_string()));
        }
        let worlds = self.world_names()?;
        let mut present = Vec::new();
        for world in &worlds {
            if exists(&self.server.join(world))? {
                present.push(world.as_str());
            }
        }
        if present.is_empty() {
            return Err(BackupError::NoWorld(worlds[0].clone()));
        }
        fs::create_dir_all(&self.dir).map_err(io_error("no pude crear la carpeta de copias"))?;
        // Se escribe aparte y se renombra: nunca queda a la vista una copia a medias.
        let partial = self.dir.join(format!(".{name}.partial"));
        let written = write_archive(&partial, &self.server, &present).and_then(|()| {
            fs::rename(&partial, &target).map_err(io_error("no pude terminar la copia"))
        });
        if written.is_err() {
            discard(fs::remove_file(&partial), &partial);
        }
        written
    }

    /// Guarda el estado actual y extrae la copia `name` aparte, sin tocar aún
    /// los mundos del servidor.
    pub fn prepare_restore(&self, name: &str) -> Result<Restore, BackupError> {
        let archive = self.existing(name)?;
        let worlds = self.world_names()?;
        let safety_copy = self.create_safety_copy()?;

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let staging = self.dir.join(format!(".restore-{nanos}"));
        let restore = Restore {
            server: self.server.clone(),
            staging,
            worlds,
            safety_copy,
        };
        let new = restore.staging.join("new");
        let extracted = extract(&archive, &new, &restore.worlds).and_then(|()| {
            if new.join(&restore.worlds[0]).is_dir() {
                Ok(())
            } else {
                Err(BackupError::BadArchive(format!(
                    "no contiene el mundo '{}' (¿cambió level-name?)",
                    restore.worlds[0]
                )))
            }
        });
        match extracted {
            Ok(()) => Ok(restore),
            Err(e) => {
                restore.discard();
                Err(e)
            }
        }
    }

    /// Copia automática previa a restaurar; `None` si no hay mundo que guardar.
    fn create_safety_copy(&self) -> Result<Option<String>, BackupError> {
        let stamp: String = iso_from_unix(unix_now())
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        let base = format!("antes-de-restaurar-{stamp}");
        let mut name = base.clone();
        let mut attempt = 1;
        loop {
            match self.create(&name) {
                Ok(()) => return Ok(Some(name)),
                Err(BackupError::NoWorld(_)) => return Ok(None),
                Err(BackupError::AlreadyExists(_)) => {
                    attempt += 1;
                    name = format!("{base}-{attempt}");
                }
                Err(e) => return Err(e),
            }
        }
    }
}

/// Una copia ya extraída, pendiente de sustituir a los mundos actuales.
#[derive(Debug)]
pub struct Restore {
    server: PathBuf,
    staging: PathBuf,
    worlds: [String; 3],
    safety_copy: Option<String>,
}

impl Restore {
    /// Intercambia los mundos si el servidor sigue apagado. Devuelve el nombre
    /// de la copia del estado anterior.
    pub fn apply(self, status: ServerStatus) -> Result<Option<String>, BackupError> {
        let swapped =
            ensure_stopped(status).and_then(|()| swap(&self.server, &self.staging, &self.worlds));
        // Si no se pudo deshacer, la carpeta temporal tiene los originales.
        if !matches!(swapped, Err(BackupError::Rollback(_))) {
            self.discard();
        }
        swapped.map(|()| self.safety_copy)
    }

    fn discard(&self) {
        discard(fs::remove_dir_all(&self.staging), &self.staging);
    }
}

/// Limpieza de temporales: un fallo no cambia el resultado, solo se registra.
fn discard(removed: io::Result<()>, path: &Path) {
    match removed {
        Err(e) if e.kind() != ErrorKind::NotFound => {
            tracing::warn!("copias: no pude borrar '{}': {e}", path.display());
        }
        _ => {}
    }
}

fn exists(path: &Path) -> Result<bool, BackupError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io_error(format!("no pude comprobar '{}'", path.display()))(
            e,
        )),
    }
}

/// Contenido del archivo, o vacío si no existe.
/// Carpeta del mundo principal según `server.properties` (`world` si no dice otra).
pub(crate) fn level_name(server: &Path) -> Result<String, BackupError> {
    let properties = read_optional(&server.join("server.properties"))?;
    let level = properties
        .lines()
        .filter_map(|line| line.trim().strip_prefix("level-name="))
        .map(str::trim)
        .next_back()
        .filter(|value| !value.is_empty())
        .unwrap_or("world");
    validate_server_id(level).map_err(|_| BackupError::LevelName(level.to_string()))?;
    Ok(level.to_string())
}

fn read_optional(path: &Path) -> Result<String, BackupError> {
    match fs::read(path) {
        Ok(data) => Ok(String::from_utf8_lossy(&data).into_owned()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(io_error(format!("no pude leer '{}'", path.display()))(e)),
    }
}

fn write_archive(dest: &Path, server: &Path, worlds: &[&str]) -> Result<(), BackupError> {
    let writing = || io_error("no pude escribir la copia");
    let file = File::create(dest).map_err(writing())?;
    let gzip = GzEncoder::new(BufWriter::new(file), Compression::default());
    let mut tar = tar::Builder::new(gzip);
    // Las entradas dispersas complicarían la validación al extraer.
    tar.sparse(false);
    for world in worlds {
        let source = server.join(world);
        let meta = fs::symlink_metadata(&source).map_err(writing())?;
        if !meta.is_dir() {
            return Err(BackupError::SpecialFile((*world).to_string()));
        }
        append_tree(&mut tar, &source, Path::new(world))?;
    }
    let file = tar
        .into_inner()
        .and_then(GzEncoder::finish)
        .map_err(writing())?
        .into_inner()
        .map_err(|e| writing()(e.into_error()))?;
    file.sync_all().map_err(writing())
}

/// Añade `source` y su contenido como `name`, sin seguir enlaces simbólicos.
fn append_tree<W: io::Write>(
    tar: &mut tar::Builder<W>,
    source: &Path,
    name: &Path,
) -> Result<(), BackupError> {
    let adding = || io_error(format!("no pude copiar '{}'", name.display()));
    let kind = fs::symlink_metadata(source).map_err(adding())?.file_type();
    if kind.is_file() {
        let mut file = File::open(source).map_err(adding())?;
        tar.append_file(name, &mut file).map_err(adding())
    } else if kind.is_dir() {
        tar.append_dir(name, source).map_err(adding())?;
        for entry in fs::read_dir(source).map_err(adding())? {
            let entry = entry.map_err(adding())?;
            append_tree(tar, &entry.path(), &name.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        Err(BackupError::SpecialFile(name.display().to_string()))
    }
}

/// Extrae en `dest` (una carpeta nueva). Solo admite carpetas y archivos
/// normales dentro de las carpetas de mundo.
fn extract(archive: &Path, dest: &Path, worlds: &[String]) -> Result<(), BackupError> {
    let reading = || io_error("no pude extraer la copia (¿está dañada o falta espacio?)");
    let file = File::open(archive).map_err(reading())?;
    let mut tar = tar::Archive::new(GzDecoder::new(BufReader::new(file)));
    fs::create_dir_all(dest).map_err(reading())?;
    for entry in tar.entries().map_err(reading())? {
        let mut entry = entry.map_err(reading())?;
        let path = entry.path().map_err(reading())?.into_owned();
        let mut parts = path.components();
        let in_world = matches!(
            parts.next(),
            Some(Component::Normal(first)) if worlds.iter().any(|w| first == w.as_str())
        );
        if !in_world || !parts.all(|c| matches!(c, Component::Normal(_))) {
            return Err(BackupError::BadArchive(format!(
                "ruta no permitida '{}'",
                path.display()
            )));
        }
        let target = dest.join(&path);
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            fs::create_dir_all(&target).map_err(reading())?;
        } else if kind.is_file() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(reading())?;
            }
            let mut output = File::create_new(&target).map_err(reading())?;
            io::copy(&mut entry, &mut output).map_err(reading())?;
        } else {
            return Err(BackupError::BadArchive(format!(
                "'{}' no es un archivo ni una carpeta",
                path.display()
            )));
        }
    }
    // Leer hasta el final comprueba el CRC del gzip.
    io::copy(&mut tar.into_inner(), &mut io::sink()).map_err(reading())?;
    Ok(())
}

/// Aparta los mundos actuales a `staging/old` y pone los de `staging/new`.
/// Si algo falla, deshace los movimientos.
fn swap(server: &Path, staging: &Path, worlds: &[String]) -> Result<(), BackupError> {
    let new = staging.join("new");
    let old = staging.join("old");
    fs::create_dir_all(&old).map_err(io_error("no pude preparar el intercambio"))?;
    let mut done: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut step = |from: PathBuf, to: PathBuf| -> Result<(), BackupError> {
        if exists(&from)? {
            fs::rename(&from, &to)
                .map_err(io_error(format!("no pude mover '{}'", from.display())))?;
            done.push((from, to));
        }
        Ok(())
    };
    let result = worlds.iter().try_for_each(|world| {
        step(server.join(world), old.join(world))?;
        step(new.join(world), server.join(world))
    });
    if result.is_err() {
        for (from, to) in done.iter().rev() {
            if let Err(e) = fs::rename(to, from) {
                tracing::error!("copias: no pude devolver '{}': {e}", from.display());
                return Err(BackupError::Rollback(old.display().to_string()));
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, content: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    fn setup() -> (tempfile::TempDir, Backups) {
        let root = tempfile::tempdir().unwrap();
        let server = root.path().join("srv");
        write(&server.join("server.env"), "SERVER_TYPE=\"paper\"\n");
        write(&server.join("server.properties"), "level-name=mundo\n");
        write(&server.join("mundo/region/r.0.0.mca"), "original");
        write(&server.join("mundo_nether/level.dat"), "nether");
        let backups = Backups::new(root.path(), &root.path().join("public"), "srv").unwrap();
        (root, backups)
    }

    /// Escribe una copia a mano con una entrada de nombre y tipo arbitrarios.
    fn forge_archive(backups: &Backups, entry: &str, kind: tar::EntryType) {
        fs::create_dir_all(&backups.dir).unwrap();
        let file = File::create(backups.path("mala").unwrap()).unwrap();
        let mut tar = tar::Builder::new(GzEncoder::new(file, Compression::fast()));
        for (name, kind) in [("mundo/a", tar::EntryType::Regular), (entry, kind)] {
            // El nombre se escribe a mano: `tar` no deja crear rutas con `..`.
            let mut header = tar::Header::new_gnu();
            header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            header.set_entry_type(kind);
            header.set_size(0);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append(&header, io::empty()).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap();
    }

    fn assert_untouched(backups: &Backups) {
        assert_eq!(
            read(&backups.server.join("mundo/region/r.0.0.mca")),
            "original"
        );
        assert_eq!(
            read(&backups.server.join("mundo_nether/level.dat")),
            "nether"
        );
        let leftovers = fs::read_dir(&backups.dir)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with('.')
            })
            .count();
        assert_eq!(leftovers, 0, "quedaron temporales");
    }

    #[test]
    fn create_and_restore_round_trip() {
        let (_root, backups) = setup();
        backups.create("uno").unwrap();
        assert!(matches!(
            backups.create("uno"),
            Err(BackupError::AlreadyExists(_))
        ));
        let server = &backups.server;
        write(&server.join("mundo/region/r.0.0.mca"), "cambiado");
        write(&server.join("mundo/nuevo"), "x");
        write(&server.join("mundo_the_end/level.dat"), "end");

        let restore = backups.prepare_restore("uno").unwrap();
        let safety = restore.apply(ServerStatus::Stopped).unwrap().unwrap();

        assert_eq!(read(&server.join("mundo/region/r.0.0.mca")), "original");
        assert_eq!(read(&server.join("mundo_nether/level.dat")), "nether");
        assert!(!server.join("mundo/nuevo").exists());
        assert!(!server.join("mundo_the_end").exists());
        let names: Vec<_> = backups
            .list()
            .unwrap()
            .into_iter()
            .map(|b| b.name)
            .collect();
        assert!(names.contains(&"uno".to_string()) && names.contains(&safety));

        // La copia automática recupera lo que había antes de restaurar.
        let back = backups.prepare_restore(&safety).unwrap();
        back.apply(ServerStatus::Stopped).unwrap();
        assert_eq!(read(&server.join("mundo/region/r.0.0.mca")), "cambiado");
        assert_eq!(read(&server.join("mundo_the_end/level.dat")), "end");
    }

    #[test]
    fn a_running_server_is_refused() {
        for status in [
            ServerStatus::Running,
            ServerStatus::Restarting,
            ServerStatus::Unknown,
        ] {
            assert!(matches!(
                ensure_stopped(status),
                Err(BackupError::NotStopped)
            ));
        }
        assert!(ensure_stopped(ServerStatus::Stopped).is_ok());

        let (_root, backups) = setup();
        backups.create("uno").unwrap();
        let restore = backups.prepare_restore("uno").unwrap();
        assert!(restore.apply(ServerStatus::Running).is_err());
        assert_untouched(&backups);
    }

    #[test]
    fn malicious_names_and_entries_are_rejected() {
        let (root, backups) = setup();
        for name in ["../x", "/etc/passwd", "..", ".oculta"] {
            assert!(backups.create(name).is_err(), "{name}");
            assert!(backups.prepare_restore(name).is_err(), "{name}");
            assert!(backups.existing(name).is_err(), "{name}");
        }
        assert!(Backups::new(root.path(), &root.path().join("public"), "..").is_err());
        assert!(matches!(
            Backups::new(root.path(), root.path(), "srv"),
            Err(BackupError::Published)
        ));

        for (entry, kind) in [
            ("mundo/../../evil", tar::EntryType::Regular),
            ("/tmp/evil", tar::EntryType::Regular),
            ("server.properties", tar::EntryType::Regular),
            ("mundo/enlace", tar::EntryType::Symlink),
        ] {
            forge_archive(&backups, entry, kind);
            let error = backups.prepare_restore("mala").unwrap_err();
            assert!(
                matches!(error, BackupError::BadArchive(_)),
                "{entry}: {error}"
            );
            assert_untouched(&backups);
        }
        assert!(!root.path().join("evil").exists());
    }

    #[test]
    fn a_damaged_backup_leaves_the_world_intact() {
        let (_root, backups) = setup();
        backups.create("uno").unwrap();
        let path = backups.existing("uno").unwrap();
        let data = fs::read(&path).unwrap();
        fs::write(&path, &data[..data.len() / 2]).unwrap();

        assert!(backups.prepare_restore("uno").is_err());
        assert_untouched(&backups);
    }

    #[test]
    fn a_failed_swap_is_rolled_back() {
        let (_root, backups) = setup();
        let staging = backups.dir.join(".restore-prueba");
        write(&staging.join("new/mundo/region/r.0.0.mca"), "copia");
        // El segundo "mundo" falla al comprobarse (nombre demasiado largo).
        let worlds = ["mundo".to_string(), "x".repeat(300)];

        assert!(swap(&backups.server, &staging, &worlds).is_err());
        assert_eq!(
            read(&backups.server.join("mundo/region/r.0.0.mca")),
            "original"
        );
        assert_eq!(read(&staging.join("new/mundo/region/r.0.0.mca")), "copia");
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_not_followed_and_leave_no_partial_file() {
        let (root, backups) = setup();
        write(&root.path().join("secreto"), "x");
        std::os::unix::fs::symlink(root.path().join("secreto"), backups.server.join("mundo/l"))
            .unwrap();
        assert!(matches!(
            backups.create("uno"),
            Err(BackupError::SpecialFile(_))
        ));
        assert_eq!(fs::read_dir(&backups.dir).unwrap().count(), 0);
    }

    #[test]
    fn proxies_missing_worlds_and_odd_level_names_are_explained() {
        let (_root, backups) = setup();
        let properties = backups.server.join("server.properties");
        write(&properties, "level-name=../otro\n");
        assert!(matches!(
            backups.create("a"),
            Err(BackupError::LevelName(_))
        ));
        // Sin level-name es `world`, que aquí no existe.
        write(&properties, "motd=x\n");
        assert!(matches!(backups.create("a"), Err(BackupError::NoWorld(w)) if w == "world"));
        write(
            &backups.server.join("server.env"),
            "SERVER_TYPE=\"velocity\"\n",
        );
        assert!(matches!(backups.create("a"), Err(BackupError::Proxy)));
    }
}
