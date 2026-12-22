//! Cada invitación tiene una copia privada e inmutable y un contador actualizado antes de entregar el archivo.
use crate::own_mods::sha256_hex;
use anyhow::{ensure, Result as DiskResult};
use axum::{
    body::Bytes,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use protocol::ServerEvent;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

static INVITES: OnceLock<Mutex<Registry>> = OnceLock::new();
pub fn enabled() -> bool {
    INVITES.get().is_some()
}
pub fn enable(root: &Path, web: &Path) -> DiskResult<()> {
    let dir = root.join(".invitaciones");
    fs::create_dir_all(web)?;
    ensure!(
        !dir.is_symlink(),
        "El almacén de invitaciones no admite enlaces."
    );
    fs::create_dir_all(&dir)?;
    let dir = dir.canonicalize()?;
    let web = web.canonicalize()?;
    ensure!(
        !dir.starts_with(&web) && !web.starts_with(&dir),
        "El almacén de invitaciones debe estar fuera de la web pública."
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    }
    let registry = Registry::new(dir);
    registry.cleanup(now())?;
    INVITES
        .set(Mutex::new(registry))
        .map_err(|_| anyhow::anyhow!("Registro ya inicializado"))?;
    tokio::spawn(async {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            let result =
                tokio::task::spawn_blocking(|| store()?.cleanup(now()).map_err(|e| e.to_string()))
                    .await;
            if !matches!(result, Ok(Ok(_))) {
                tracing::error!("No se pudieron depurar las invitaciones");
            }
        }
    });
    Ok(())
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn store() -> Result<std::sync::MutexGuard<'static, Registry>, String> {
    INVITES
        .get()
        .ok_or("Servidor web desactivado.")?
        .lock()
        .map_err(|_| "Registro de invitaciones no disponible.".into())
}
#[derive(serde::Serialize, serde::Deserialize)]
struct Invite {
    title: String,
    digest: String,
    expires: u64,
    remaining: Option<u16>,
    downloads: u32,
}
struct Registry {
    dir: PathBuf,
    start: Instant,
    attempts: u16,
}
const INVALID: &str = "Invitación inválida, vencida o agotada.";
impl Registry {
    fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            start: Instant::now(),
            attempts: 0,
        }
    }
    fn path(&self, code: &str) -> PathBuf {
        self.dir
            .join(sha256_hex(code.as_bytes()))
            .with_extension("json")
    }
    fn write(&self, path: &Path, bytes: &[u8]) -> DiskResult<()> {
        let mut file = tempfile::NamedTempFile::new_in(&self.dir)?;
        file.write_all(bytes)?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    }
    fn metadata(path: &Path) -> DiskResult<Invite> {
        let meta = path.symlink_metadata()?;
        ensure!(
            meta.is_file() && meta.len() <= 65536,
            "Ficha de invitación inválida"
        );
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }
    fn remove(path: &Path) -> DiskResult<()> {
        fs::remove_file(path)?;
        let pack = path.with_extension("mrpack");
        if pack.try_exists()? {
            fs::remove_file(pack)?;
        }
        Ok(())
    }
    fn cleanup(&self, at: u64) -> DiskResult<(usize, u64)> {
        let mut count = 0;
        let mut size = 0;
        for entry in fs::read_dir(&self.dir)? {
            let path = entry?.path();
            if !path
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
            {
                continue;
            }
            if path.extension().is_some_and(|s| s == "mrpack")
                && !path.with_extension("json").try_exists()?
                && path.try_exists()?
            {
                fs::remove_file(path)?;
                continue;
            }
            if !path.extension().is_some_and(|s| s == "json") {
                continue;
            }
            let entry = match Self::metadata(&path) {
                Ok(v) => v,
                Err(e) => {
                    tracing::warn!("Ficha de invitación ilegible: {e}");
                    continue;
                }
            };
            if entry.expires <= at {
                Self::remove(&path)?;
                continue;
            }
            let pack = path.with_extension("mrpack");
            if entry.remaining == Some(0) {
                if pack.try_exists()? {
                    fs::remove_file(pack)?;
                }
            } else if pack.try_exists()? {
                size += pack.symlink_metadata()?.len();
            } else {
                Self::remove(&path)?;
                continue;
            }
            count += 1;
        }
        Ok((count, size))
    }
    fn insert(&self, code: &str, entry: &Invite, bytes: &[u8]) -> DiskResult<()> {
        let path = self.path(code);
        ensure!(!path.try_exists()?, "Código repetido.");
        self.write(&path.with_extension("mrpack"), bytes)?;
        self.write(&path, &serde_json::to_vec(entry)?)
    }
    fn event(&self, code: String, revoke: bool, at: u64) -> Result<ServerEvent, String> {
        let path = self.path(&code);
        let entry = Self::metadata(&path).map_err(|_| INVALID)?;
        if revoke {
            Self::remove(&path).map_err(|e| e.to_string())?;
        }
        if entry.expires <= at {
            return Err(INVALID.into());
        }
        Ok(ServerEvent::PackInvite {
            code,
            title: entry.title,
            downloads: entry.downloads,
            remaining: entry.remaining,
            minutes: (entry.expires - at).div_ceil(60),
            revoked: revoke,
        })
    }
    fn use_code(&mut self, code: &str, at: u64) -> Result<Bytes, StatusCode> {
        if self.start.elapsed() >= Duration::from_secs(60) {
            self.start = Instant::now();
            self.attempts = 0;
        }
        if self.attempts >= 300 {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        self.attempts += 1;
        let path = self.path(code);
        let mut entry = Self::metadata(&path).map_err(|_| StatusCode::NOT_FOUND)?;
        if entry.expires <= at || entry.remaining == Some(0) {
            return Err(StatusCode::NOT_FOUND);
        }
        let pack = path.with_extension("mrpack");
        let error = StatusCode::INTERNAL_SERVER_ERROR;
        let meta = pack.symlink_metadata().map_err(|_| error)?;
        if !meta.is_file() || meta.len() > protocol::MAX_LOCAL_PACK as u64 {
            return Err(error);
        }
        let bytes = fs::read(&pack).map_err(|_| error)?;
        if sha256_hex(&bytes) != entry.digest {
            return Err(error);
        }
        entry.downloads = entry.downloads.saturating_add(1);
        if let Some(n) = &mut entry.remaining {
            *n -= 1;
        }
        self.write(&path, &serde_json::to_vec(&entry).map_err(|_| error)?)
            .map_err(|_| error)?;
        Ok(bytes.into())
    }
}
pub fn share(encoded: String, hours: u16, uses: u16) -> Result<ServerEvent, String> {
    if !enabled() {
        return Err(
            "Activá el servidor web del agente y configurá HTTPS para compartir códigos.".into(),
        );
    }
    if !(1..=168).contains(&hours) || encoded.len() > protocol::MAX_LOCAL_PACK * 4 / 3 + 4 {
        return Err("Máximo 7 días y 40 MiB por pack.".into());
    }
    let bytes = STANDARD.decode(encoded).map_err(|_| "Archivo inválido.")?;
    if bytes.len() > protocol::MAX_LOCAL_PACK {
        return Err("El paquete supera 40 MiB.".into());
    }
    let title = {
        use lumineria_common::mrpack;
        let mut zip = mrpack::open_pack(std::io::Cursor::new(&bytes))?;
        let index = mrpack::read_index(&mut zip)?;
        mrpack::parse_index(&index, |f| f.client_supported())?
            .0
            .title
    };

    let registry = store()?;
    let now = now();
    let (count, size) = registry.cleanup(now).map_err(|e| e.to_string())?;
    if count >= 500 || size + bytes.len() as u64 > 256 * 1024 * 1024 {
        return Err("Sin espacio para más invitaciones.".into());
    }
    let code = format!(
        "LUM-{:08X}-{:08X}-{:08X}",
        rand::random::<u32>(),
        rand::random::<u32>(),
        rand::random::<u32>()
    );
    let entry = Invite {
        title,
        digest: sha256_hex(&bytes),
        expires: now + 3600 * u64::from(hours),
        remaining: (uses != 0).then_some(uses),
        downloads: 0,
    };
    registry
        .insert(&code, &entry, &bytes)
        .map_err(|e| e.to_string())?;
    registry.event(code, false, now)
}
pub fn manage(code: String, revoke: bool) -> Result<ServerEvent, String> {
    store()?.event(code, revoke, now())
}
pub async fn redeem(code: String) -> Response {
    let bytes = match tokio::task::spawn_blocking(move || {
        store()
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
            .use_code(&code, now())
    })
    .await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(status)) => return status.into_response(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    (
        [
            ("cache-control", "private, no-store"),
            ("content-type", "application/octet-stream"),
            ("x-content-type-options", "nosniff"),
        ],
        bytes,
    )
        .into_response()
}

#[test]
fn reinicio_expiracion_revocacion_y_limite() {
    let temp = tempfile::tempdir().unwrap();
    let open = || Registry::new(temp.path().to_owned());
    let mut r = open();
    for code in ["uno", "dos", "tres", "roto"] {
        r.insert(
            code,
            &Invite {
                title: "Prueba".into(),
                digest: sha256_hex(b"zip"),
                expires: 101,
                remaining: Some(2),
                downloads: 0,
            },
            b"zip",
        )
        .unwrap();
    }
    assert!(r.use_code("incorrecto", 100).is_err());
    assert!(r.use_code("uno", 100).is_ok());
    let mut r = open();
    assert!(r.use_code("uno", 100).is_ok());
    assert!(open().use_code("uno", 100).is_err());
    assert!(r.use_code("dos", 101).is_err());
    r.event("tres".into(), true, 100).unwrap();
    assert!(open().use_code("tres", 100).is_err());
    fs::write(r.path("roto").with_extension("mrpack"), b"x").unwrap();
    assert!(r.use_code("roto", 100).is_err());
    assert_eq!(r.cleanup(101).unwrap(), (0, 0));
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
}
