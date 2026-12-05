//! packwiz: dónde está, cómo se instala solo (sin sudo ni Go del sistema) y
//! cómo se ejecuta `packwiz refresh`.
//!
//! Lo que instala el agente vive en `<root>/.tools`.

use super::deps::find_in_path;
use super::go_toolchain;
use anyhow::Context;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;
use tokio::process::Command;
use tokio::sync::{watch, Mutex};

/// Commit fijado de packwiz: para actualizarlo, cambiar esta pseudo-versión.
const PACKWIZ_MODULE: &str = "github.com/packwiz/packwiz@v0.0.0-20261014010756-170b22d78595";
const BUILD_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// Carpetas de trabajo que sobran una vez compilado packwiz.
const BUILD_DIRS: [&str; 4] = ["go", "gopath", "gocache", "staging"];

static TOOLS_DIR: OnceLock<PathBuf> = OnceLock::new();

#[derive(Debug, thiserror::Error)]
pub enum PackwizError {
    #[error("packwiz no está instalado y el agente no tiene carpeta donde instalarlo")]
    NotInitialized,
    #[error("No pude instalar packwiz: {0}")]
    Install(String),
    #[error("No pude ejecutar packwiz: {0}")]
    Spawn(#[from] std::io::Error),
    #[error("'packwiz refresh' falló: {0}")]
    Refresh(String),
}

/// Estado de la instalación automática, para mostrarlo en el manager.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallState {
    Idle,
    Installing { step: &'static str, percentage: u8 },
    Ready,
    Failed(String),
}

fn state() -> &'static watch::Sender<InstallState> {
    static STATE: OnceLock<watch::Sender<InstallState>> = OnceLock::new();
    STATE.get_or_init(|| watch::Sender::new(InstallState::Idle))
}

pub fn subscribe() -> watch::Receiver<InstallState> {
    state().subscribe()
}

fn publish_state(new: InstallState) {
    state().send_if_modified(|current| {
        let changed = *current != new;
        *current = new;
        changed
    });
}

fn progress(step: &'static str, percentage: u8) {
    publish_state(InstallState::Installing { step, percentage });
}

/// Fija la carpeta raíz del agente. Se llama una vez, al arrancar.
pub fn init(root: &Path) {
    let _ = TOOLS_DIR.set(root.join(".tools"));
}

fn binary_name() -> String {
    format!("packwiz{}", std::env::consts::EXE_SUFFIX)
}

fn managed_bin(tools: &Path) -> PathBuf {
    tools.join("bin").join(binary_name())
}

/// Dónde deja los binarios un `go install` hecho por el usuario.
fn user_go_bin_dir() -> Option<PathBuf> {
    if let Some(gobin) = std::env::var_os("GOBIN") {
        return Some(PathBuf::from(gobin));
    }
    if let Some(gopath) = std::env::var_os("GOPATH") {
        return Some(PathBuf::from(gopath).join("bin"));
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(PathBuf::from(home).join("go").join("bin"))
}

/// packwiz ya disponible: en el PATH, en `~/go/bin` o instalado por el agente.
fn resolve() -> Option<PathBuf> {
    find_in_path("packwiz").or_else(|| {
        [
            user_go_bin_dir().map(|dir| dir.join(binary_name())),
            TOOLS_DIR.get().map(|tools| managed_bin(tools)),
        ]
        .into_iter()
        .flatten()
        .find(|path| path.is_file())
    })
}

/// Devuelve el binario de packwiz, instalándolo antes si no está.
pub async fn ensure() -> Result<PathBuf, PackwizError> {
    static LOCK: Mutex<()> = Mutex::const_new(());
    single_flight(&LOCK, resolve, async {
        let tools = TOOLS_DIR.get().ok_or(PackwizError::NotInitialized)?;
        tracing::info!("packwiz no encontrado: instalando en {}", tools.display());
        match install(tools).await {
            Ok(path) => {
                tracing::info!("✔ packwiz instalado en {}", path.display());
                publish_state(InstallState::Ready);
                Ok(path)
            }
            Err(e) => {
                let error = PackwizError::Install(format!("{e:#}"));
                tracing::error!("{error}");
                publish_state(InstallState::Failed(error.to_string()));
                Err(error)
            }
        }
    })
    .await
}

/// Ejecuta `install` solo si `find` no encuentra nada; los que llegan mientras
/// tanto esperan y reutilizan el resultado.
async fn single_flight<E>(
    lock: &Mutex<()>,
    find: impl Fn() -> Option<PathBuf>,
    install: impl std::future::Future<Output = Result<PathBuf, E>>,
) -> Result<PathBuf, E> {
    if let Some(path) = find() {
        return Ok(path);
    }
    let _guard = lock.lock().await;
    match find() {
        Some(path) => Ok(path),
        None => install.await,
    }
}

async fn install(tools: &Path) -> anyhow::Result<PathBuf> {
    progress("Preparando la instalación de packwiz", 0);
    tokio::fs::create_dir_all(tools.join("bin"))
        .await
        .with_context(|| format!("no pude crear {}", tools.display()))?;

    // Un Go del sistema demasiado viejo o roto no debe impedir la instalación.
    let mut built = false;
    if let Some(go) = find_in_path("go") {
        match build(&go, tools).await {
            Ok(()) => built = true,
            Err(e) => tracing::warn!("El Go del sistema no sirvió ({e:#}); descargo el oficial"),
        }
    }
    if !built {
        let go = download_go(tools).await?;
        build(&go, tools).await?;
    }

    let target = managed_bin(tools);
    tokio::fs::rename(tools.join("staging").join(binary_name()), &target)
        .await
        .context("no pude mover packwiz a su carpeta")?;
    for dir in BUILD_DIRS {
        match tokio::fs::remove_dir_all(tools.join(dir)).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                tracing::warn!("no pude limpiar {dir}: {e}")
            }
            _ => {}
        }
    }
    Ok(target)
}

async fn download_go(tools: &Path) -> anyhow::Result<PathBuf> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .read_timeout(Duration::from_secs(60))
        .build()?;
    progress("Descargando Go", 5);
    go_toolchain::ensure(&client, tools, |downloaded, total| {
        if let Some(total) = total.filter(|t| *t > 0) {
            let share = (downloaded.min(total) * 65 / total) as u8;
            progress("Descargando Go", 5 + share);
        }
    })
    .await
}

/// Go no entiende las rutas `\\?\C:\...` que devuelve `canonicalize` en Windows.
fn plain_path(path: &Path) -> PathBuf {
    match path.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
        Some(rest) if rest.get(1..2) == Some(":") => PathBuf::from(rest),
        _ => path.to_path_buf(),
    }
}

/// `go install` de packwiz sin tocar nada del usuario: todo queda en `tools`.
async fn build(go: &Path, tools: &Path) -> anyhow::Result<()> {
    progress("Compilando packwiz (puede tardar unos minutos)", 75);
    let tools = plain_path(tools);
    let mut cmd = Command::new(go);
    cmd.args(["install", PACKWIZ_MODULE])
        .current_dir(&tools)
        .env("GOBIN", tools.join("staging"))
        .env("GOPATH", tools.join("gopath"))
        .env("GOMODCACHE", tools.join("gopath").join("pkg").join("mod"))
        .env("GOCACHE", tools.join("gocache"))
        .env("GOENV", "off")
        // Sin esto la caché de módulos queda de solo lectura y no se puede borrar.
        .env("GOFLAGS", "-modcacherw")
        .env("GOTOOLCHAIN", "auto")
        // Algunas distros usan `direct` por defecto, que necesita git.
        .env("GOPROXY", "https://proxy.golang.org,direct")
        .env("GOSUMDB", "sum.golang.org")
        .env("CGO_ENABLED", "0")
        .env_remove("GOROOT")
        .env_remove("GOOS")
        .env_remove("GOARCH")
        .env_remove("GOWORK")
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW

    let output = tokio::time::timeout(BUILD_TIMEOUT, cmd.output())
        .await
        .context("la compilación de packwiz tardó demasiado")?
        .context("no pude ejecutar go")?;
    if !output.status.success() {
        anyhow::bail!("'go install' falló: {}", failure_detail(&output));
    }
    Ok(())
}

/// Lo que explicó un proceso que falló: stderr o, si está vacío, stdout.
fn failure_detail(output: &std::process::Output) -> String {
    [&output.stderr, &output.stdout]
        .into_iter()
        .map(|bytes| String::from_utf8_lossy(bytes).trim().to_string())
        .find(|text| !text.is_empty())
        .unwrap_or_else(|| output.status.to_string())
}

/// `packwiz refresh` en `pack_dir`. Devuelve lo que imprimió.
pub async fn refresh(pack_dir: &Path) -> Result<String, PackwizError> {
    run_refresh(&ensure().await?, pack_dir).await
}

async fn run_refresh(packwiz: &Path, pack_dir: &Path) -> Result<String, PackwizError> {
    let output = Command::new(packwiz)
        .arg("refresh")
        .current_dir(pack_dir)
        .output()
        .await?;
    if !output.status.success() {
        return Err(PackwizError::Refresh(failure_detail(&output)));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn concurrent_callers_install_only_once() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("packwiz");
        let lock = Mutex::new(());
        let installs = AtomicUsize::new(0);
        let find = || bin.is_file().then(|| bin.clone());
        let call = || {
            single_flight(&lock, find, async {
                installs.fetch_add(1, Ordering::SeqCst);
                tokio::task::yield_now().await;
                std::fs::write(&bin, b"")?;
                Ok::<_, std::io::Error>(bin.clone())
            })
        };

        let (a, b, c) = tokio::join!(call(), call(), call());

        assert_eq!(installs.load(Ordering::SeqCst), 1);
        for result in [a, b, c] {
            assert_eq!(result.unwrap(), bin);
        }
    }

    #[tokio::test]
    async fn refresh_reports_spawn_errors_and_failed_exits() {
        let dir = tempfile::tempdir().unwrap();
        let missing = run_refresh(&dir.path().join("no-existe"), dir.path()).await;
        assert!(matches!(missing, Err(PackwizError::Spawn(_))));

        #[cfg(unix)]
        {
            let failed = run_refresh(Path::new("false"), dir.path()).await;
            assert!(matches!(failed, Err(PackwizError::Refresh(_))));
        }
    }

    #[test]
    fn plain_path_strips_only_the_verbatim_drive_prefix() {
        assert_eq!(plain_path(Path::new(r"\\?\C:\a")), Path::new(r"C:\a"));
        assert_eq!(
            plain_path(Path::new(r"\\?\UNC\srv\a")),
            Path::new(r"\\?\UNC\srv\a")
        );
        assert_eq!(plain_path(Path::new("/srv/a")), Path::new("/srv/a"));
    }
}
