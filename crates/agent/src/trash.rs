//! Papelera del agente: todo borrado pedido por el usuario se mueve a
//! `<root>/.trash/<id>/` (`data` + `meta.json`) en vez de eliminarse, y se puede
//! restaurar durante 30 días.

use crate::api::utils::{ensure_within, safe_join};
use crate::error::AgentError;
use protocol::{TrashItem, TrashKind};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const TRASH_DIR: &str = ".trash";
const DATA_NAME: &str = "data";
const META_NAME: &str = "meta.json";
pub const RETENTION_DAYS: u64 = 30;
const PURGE_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, thiserror::Error)]
pub enum TrashError {
    #[error("no hay ningún elemento '{0}' en la papelera")]
    NotFound(String),
    #[error("no se puede restaurar: ya existe '{0}'. Renómbralo o muévelo y vuelve a intentarlo")]
    AlreadyExists(String),
    #[error("no se puede restaurar: el servidor '{0}' ya no existe. Restaura primero el servidor")]
    ServerMissing(String),
    #[error("no se puede mover a la papelera algo que no existe: '{0}'")]
    SourceMissing(String),
    #[error("{0}")]
    Path(#[from] AgentError),
    #[error("papelera: {context}: {source}")]
    Io {
        context: String,
        source: std::io::Error,
    },
    #[error("papelera: metadatos ilegibles en '{id}': {source}")]
    Meta {
        id: String,
        source: serde_json::Error,
    },
}

fn io(context: impl Into<String>) -> impl FnOnce(std::io::Error) -> TrashError {
    let context = context.into();
    move |source| TrashError::Io { context, source }
}

#[derive(Debug, Clone)]
pub struct Trash {
    root: PathBuf,
}

impl Trash {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    fn dir(&self) -> PathBuf {
        self.root.join(TRASH_DIR)
    }

    fn entry_dir(&self, id: &str) -> Result<PathBuf, TrashError> {
        crate::validation::validate_server_id(id)?;
        Ok(self.dir().join(id))
    }

    /// Mueve `source` (dentro de `root`) a la papelera.
    pub async fn put(
        &self,
        source: &Path,
        kind: TrashKind,
        server: Option<&str>,
    ) -> Result<TrashItem, TrashError> {
        if tokio::fs::symlink_metadata(source).await.is_err() {
            return Err(TrashError::SourceMissing(source.display().to_string()));
        }
        let original_path = self.relative(source)?;
        let (entry, item) = self.new_entry(original_path, kind, server).await?;
        tokio::fs::rename(source, entry.join(DATA_NAME))
            .await
            .map_err(io(format!("no pude mover '{}'", source.display())))?;
        self.write_meta(&entry, &item).await?;
        Ok(item)
    }

    /// Guarda en la papelera un contenido que ya no existe en disco (p. ej. el
    /// `.pw.toml` que acaba de borrar `packwiz remove`).
    pub async fn put_bytes(
        &self,
        original: &Path,
        bytes: &[u8],
        kind: TrashKind,
        server: Option<&str>,
    ) -> Result<TrashItem, TrashError> {
        let original_path = self.relative(original)?;
        let (entry, item) = self.new_entry(original_path, kind, server).await?;
        tokio::fs::write(entry.join(DATA_NAME), bytes)
            .await
            .map_err(io("no pude guardar el contenido"))?;
        self.write_meta(&entry, &item).await?;
        Ok(item)
    }

    fn relative(&self, path: &Path) -> Result<String, TrashError> {
        let rel = path
            .strip_prefix(&self.root)
            .map_err(|_| AgentError::OutsideServer(path.display().to_string()))?;
        let parts: Vec<_> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        Ok(parts.join("/"))
    }

    async fn new_entry(
        &self,
        original_path: String,
        kind: TrashKind,
        server: Option<&str>,
    ) -> Result<(PathBuf, TrashItem), TrashError> {
        use rand::RngCore;
        let now = unix_now();
        let mut salt = [0u8; 4];
        rand::rngs::OsRng.fill_bytes(&mut salt);
        let suffix: String = salt.iter().map(|b| format!("{b:02x}")).collect();
        let id = format!("{now}-{suffix}");
        let entry = self.dir().join(&id);
        tokio::fs::create_dir_all(&entry)
            .await
            .map_err(io("no pude crear la carpeta de la papelera"))?;
        let item = TrashItem {
            id,
            original_path,
            kind,
            server: server.map(str::to_string),
            deleted_at: iso_from_unix(now),
        };
        Ok((entry, item))
    }

    async fn write_meta(&self, entry: &Path, item: &TrashItem) -> Result<(), TrashError> {
        let json = serde_json::to_vec_pretty(item).map_err(|source| TrashError::Meta {
            id: item.id.clone(),
            source,
        })?;
        tokio::fs::write(entry.join(META_NAME), json)
            .await
            .map_err(io("no pude escribir meta.json"))
    }

    async fn read_meta(&self, id: &str) -> Result<TrashItem, TrashError> {
        let entry = self.entry_dir(id)?;
        let raw = match tokio::fs::read(entry.join(META_NAME)).await {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(TrashError::NotFound(id.to_string()))
            }
            Err(e) => return Err(io("no pude leer meta.json")(e)),
        };
        let mut item: TrashItem =
            serde_json::from_slice(&raw).map_err(|source| TrashError::Meta {
                id: id.to_string(),
                source,
            })?;
        item.id = id.to_string();
        Ok(item)
    }

    /// Elementos de la papelera, los más recientes primero. Las entradas con
    /// metadatos ilegibles se omiten (se registran en el log).
    pub async fn list(&self) -> Result<Vec<TrashItem>, TrashError> {
        let mut entries = match tokio::fs::read_dir(self.dir()).await {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(io("no pude leer la papelera")(e)),
        };
        let mut items = Vec::new();
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(io("no pude leer la papelera"))?
        {
            let id = entry.file_name().to_string_lossy().into_owned();
            match self.read_meta(&id).await {
                Ok(item) => items.push(item),
                Err(e) => tracing::warn!("papelera: ignoro '{id}': {e}"),
            }
        }
        items.sort_by(|a, b| b.deleted_at.cmp(&a.deleted_at).then(b.id.cmp(&a.id)));
        Ok(items)
    }

    /// Devuelve el elemento a su ruta original. Falla si ya existe algo allí.
    pub async fn restore(&self, id: &str) -> Result<TrashItem, TrashError> {
        let item = self.read_meta(id).await?;
        let target = safe_join(&self.root, &item.original_path)?;
        ensure_within(&self.root, &target).await?;
        if tokio::fs::symlink_metadata(&target).await.is_ok() {
            return Err(TrashError::AlreadyExists(item.original_path));
        }
        if item.kind != TrashKind::Server {
            if let Some(server) = &item.server {
                if !self.root.join(server).is_dir() {
                    return Err(TrashError::ServerMissing(server.clone()));
                }
            }
        }
        if let Some(parent) = target.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(io("no pude recrear la carpeta de destino"))?;
        }
        let entry = self.entry_dir(id)?;
        tokio::fs::rename(entry.join(DATA_NAME), &target)
            .await
            .map_err(io(format!("no pude restaurar '{}'", item.original_path)))?;
        remove_entry(&entry).await?;
        Ok(item)
    }

    pub async fn delete(&self, id: &str) -> Result<(), TrashError> {
        self.read_meta(id).await?;
        remove_entry(&self.entry_dir(id)?).await
    }

    /// Vacía la papelera; devuelve cuántos elementos había.
    pub async fn empty(&self) -> Result<usize, TrashError> {
        let items = self.list().await?;
        for item in &items {
            self.delete(&item.id).await?;
        }
        Ok(items.len())
    }

    /// Borra definitivamente lo que lleva más de `days` días. `now` en segundos Unix.
    pub async fn purge_older_than(&self, days: u64, now: u64) -> Result<usize, TrashError> {
        let limit = days * 24 * 60 * 60;
        let mut purged = 0;
        for item in self.list().await? {
            let Some(at) = unix_from_iso(&item.deleted_at) else {
                continue;
            };
            if now.saturating_sub(at) > limit {
                self.delete(&item.id).await?;
                purged += 1;
            }
        }
        Ok(purged)
    }
}

async fn remove_entry(entry: &Path) -> Result<(), TrashError> {
    tokio::fs::remove_dir_all(entry)
        .await
        .map_err(io("no pude borrar el elemento definitivamente"))
}

/// Purga al arrancar y cada 24 h lo que supere la retención.
pub async fn purge_loop(root: PathBuf) {
    let trash = Trash::new(&root);
    let mut interval = tokio::time::interval(PURGE_EVERY);
    loop {
        interval.tick().await;
        match trash.purge_older_than(RETENTION_DAYS, unix_now()).await {
            Ok(0) => {}
            Ok(n) => tracing::info!(
                "papelera: {n} elemento(s) con más de {RETENTION_DAYS} días purgados"
            ),
            Err(e) => tracing::warn!("papelera: no pude purgar: {e}"),
        }
    }
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Segundos Unix → `YYYY-MM-DDTHH:MM:SSZ` (algoritmo de días civiles de H. Hinnant).
pub fn iso_from_unix(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Inversa de [`iso_from_unix`]; `None` si el texto no tiene ese formato.
pub fn unix_from_iso(iso: &str) -> Option<u64> {
    let (date, time) = iso.strip_suffix('Z')?.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (year, month, day) = (d.next()??, d.next()??, d.next()??);
    let mut t = time.split(':').map(|p| p.parse::<u64>().ok());
    let (h, m, s) = (t.next()??, t.next()??, t.next()??);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || h > 23 || m > 59 || s > 59 {
        return None;
    }
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days)
        .ok()
        .map(|d| d * 86_400 + h * 3600 + m * 60 + s)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn setup() -> (tempfile::TempDir, Trash) {
        let dir = tempfile::tempdir().unwrap();
        tokio::fs::create_dir_all(dir.path().join("srv/mods"))
            .await
            .unwrap();
        let trash = Trash::new(dir.path());
        (dir, trash)
    }

    #[test]
    fn iso_round_trips() {
        assert_eq!(iso_from_unix(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_from_unix(1_700_000_000), "2023-11-14T22:13:20Z");
        for secs in [0, 951_782_400, 1_700_000_000, 4_102_444_799] {
            assert_eq!(unix_from_iso(&iso_from_unix(secs)), Some(secs));
        }
        assert_eq!(unix_from_iso("ayer"), None);
        assert_eq!(unix_from_iso("2026-13-01T00:00:00Z"), None);
    }

    #[tokio::test]
    async fn delete_list_restore_round_trip() {
        let (dir, trash) = setup().await;
        let file = dir.path().join("srv/mods/a.jar");
        tokio::fs::write(&file, b"jar").await.unwrap();

        let item = trash.put(&file, TrashKind::Mod, Some("srv")).await.unwrap();
        assert!(!file.exists());
        assert_eq!(item.original_path, "srv/mods/a.jar");

        let items = trash.list().await.unwrap();
        assert_eq!(items, vec![item.clone()]);

        let restored = trash.restore(&item.id).await.unwrap();
        assert_eq!(restored.id, item.id);
        assert_eq!(tokio::fs::read(&file).await.unwrap(), b"jar");
        assert!(trash.list().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn restore_fails_if_original_exists() {
        let (dir, trash) = setup().await;
        let file = dir.path().join("srv/a.txt");
        tokio::fs::write(&file, b"viejo").await.unwrap();
        let item = trash
            .put(&file, TrashKind::File, Some("srv"))
            .await
            .unwrap();
        tokio::fs::write(&file, b"nuevo").await.unwrap();

        let err = trash.restore(&item.id).await.unwrap_err();
        assert!(matches!(err, TrashError::AlreadyExists(_)));
        assert!(err.to_string().contains("ya existe 'srv/a.txt'"));
        // Nada se perdió: ni lo nuevo ni lo borrado.
        assert_eq!(tokio::fs::read(&file).await.unwrap(), b"nuevo");
        assert_eq!(trash.list().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn whole_server_directory_can_be_restored() {
        let (dir, trash) = setup().await;
        tokio::fs::write(dir.path().join("srv/server.env"), b"X=1")
            .await
            .unwrap();
        let item = trash
            .put(&dir.path().join("srv"), TrashKind::Server, Some("srv"))
            .await
            .unwrap();
        assert!(!dir.path().join("srv").exists());
        trash.restore(&item.id).await.unwrap();
        assert!(dir.path().join("srv/server.env").exists());
    }

    #[tokio::test]
    async fn restoring_into_a_deleted_server_is_refused() {
        let (dir, trash) = setup().await;
        let file = dir.path().join("srv/a.txt");
        tokio::fs::write(&file, b"x").await.unwrap();
        let file_item = trash
            .put(&file, TrashKind::File, Some("srv"))
            .await
            .unwrap();
        trash
            .put(&dir.path().join("srv"), TrashKind::Server, Some("srv"))
            .await
            .unwrap();
        let err = trash.restore(&file_item.id).await.unwrap_err();
        assert!(matches!(err, TrashError::ServerMissing(_)));
    }

    #[tokio::test]
    async fn put_bytes_restores_a_vanished_file() {
        let (dir, trash) = setup().await;
        let toml = dir.path().join("srv/mods/jei.pw.toml");
        let item = trash
            .put_bytes(&toml, b"name = 'JEI'", TrashKind::Mod, Some("srv"))
            .await
            .unwrap();
        trash.restore(&item.id).await.unwrap();
        assert_eq!(tokio::fs::read(&toml).await.unwrap(), b"name = 'JEI'");
    }

    #[tokio::test]
    async fn purge_removes_only_items_older_than_retention() {
        let (dir, trash) = setup().await;
        let old = dir.path().join("srv/old.txt");
        let recent = dir.path().join("srv/recent.txt");
        tokio::fs::write(&old, b"1").await.unwrap();
        tokio::fs::write(&recent, b"2").await.unwrap();
        let old_item = trash.put(&old, TrashKind::File, Some("srv")).await.unwrap();
        let recent_item = trash
            .put(&recent, TrashKind::File, Some("srv"))
            .await
            .unwrap();

        let now = unix_now();
        let mut meta = old_item.clone();
        meta.deleted_at = iso_from_unix(now - 31 * 86_400);
        trash
            .write_meta(&trash.dir().join(&old_item.id), &meta)
            .await
            .unwrap();

        assert_eq!(
            trash.purge_older_than(RETENTION_DAYS, now).await.unwrap(),
            1
        );
        let left = trash.list().await.unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, recent_item.id);
        assert!(!trash.dir().join(&old_item.id).exists());
    }

    #[tokio::test]
    async fn delete_and_empty_are_permanent_and_ids_are_validated() {
        let (dir, trash) = setup().await;
        for name in ["a", "b"] {
            let f = dir.path().join(format!("srv/{name}.txt"));
            tokio::fs::write(&f, b"x").await.unwrap();
            trash.put(&f, TrashKind::File, Some("srv")).await.unwrap();
        }
        let first = trash.list().await.unwrap().remove(0);
        trash.delete(&first.id).await.unwrap();
        assert!(matches!(
            trash.restore(&first.id).await,
            Err(TrashError::NotFound(_))
        ));
        assert!(trash.delete("../srv").await.is_err());
        assert_eq!(trash.empty().await.unwrap(), 1);
        assert!(trash.list().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn missing_source_is_an_error() {
        let (dir, trash) = setup().await;
        let err = trash
            .put(&dir.path().join("srv/nada"), TrashKind::File, None)
            .await
            .unwrap_err();
        assert!(matches!(err, TrashError::SourceMissing(_)));
    }
}
