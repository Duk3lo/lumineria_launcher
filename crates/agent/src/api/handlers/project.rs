use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use lumineria_common::packwiz::ModMeta;
use protocol::ServerEvent;
use std::path::Path;
use tokio::fs;

// Exportar solo contenido de juego. Packwiz incluye cualquier archivo de su directorio.
async fn stage(src: &Path, dst: &Path) -> Result<()> {
    ensure!(
        src.symlink_metadata()?.is_dir() && src.join("pack.toml").symlink_metadata()?.is_file(),
        "Prepará el pack desde Mods primero"
    );
    fs::create_dir(dst).await?;
    let manifest: toml::Value = toml::from_str(&fs::read_to_string(src.join("pack.toml")).await?)?;
    let mut clean = toml::Table::new();
    for field in ["name", "version", "author", "pack-format", "versions"] {
        if let Some(value) = manifest.get(field) {
            clean.insert(field.into(), value.clone());
        }
    }
    clean.insert(
        "index".into(),
        toml::from_str::<toml::Value>("file='index.toml'")?,
    );
    fs::write(dst.join("pack.toml"), toml::to_string(&clean)?).await?;
    fs::write(dst.join("index.toml"), "hash-format = 'sha256'\n").await?;
    for folder in ["mods", "resourcepacks", "shaderpacks"] {
        let dir = src.join(folder);
        if !dir.try_exists()? {
            continue;
        }
        ensure!(dir.symlink_metadata()?.is_dir(), "Carpeta inválida");
        let out = dst.join(folder);
        fs::create_dir(&out).await?;
        let mut list = fs::read_dir(dir).await?;
        while let Some(entry) = list.next_entry().await? {
            let file = entry.file_name();
            let name = file.to_str().context("Nombre de archivo no válido")?;
            if name.starts_with('.') {
                continue;
            }
            ensure!(
                entry.file_type().await?.is_file(),
                "Revisá la subcarpeta o enlace en {folder}"
            );
            if name.ends_with(".pw.toml") {
                let meta: ModMeta = toml::from_str(&fs::read_to_string(entry.path()).await?)?;
                if meta.side == "server" {
                    continue;
                }
                ensure!(
                    matches!(meta.side.as_str(), "client" | "both"),
                    "Revisá el lado de {name}"
                );
                let url = meta.download.url.context("Falta el enlace de descarga")?;
                ensure!(
                    lumineria_common::mrpack::safe_relative(&meta.filename).is_ok()
                        && !meta.filename.contains('/'),
                    "Nombre de mod inválido"
                );
                if url.contains("/_jars/") {
                    let own = src.join("_jars").join(folder);
                    let jar = own.join(&meta.filename);
                    ensure!(
                        !src.join("_jars").is_symlink()
                            && !own.is_symlink()
                            && jar.symlink_metadata()?.is_file(),
                        "JAR propio inválido"
                    );
                    fs::copy(jar, out.join(meta.filename)).await?;
                    continue;
                }
                ensure!(
                    lumineria_common::mrpack::is_allowed_url(&url),
                    "El origen de {name} no es compatible con .mrpack"
                );
            } else if !name.ends_with(".jar") && !name.ends_with(".zip") {
                continue;
            }
            fs::copy(entry.path(), out.join(file)).await?;
        }
    }
    Ok(())
}

pub(super) async fn export(
    root: &Path,
    id: String,
    invitation: Option<(u16, u16)>,
) -> Result<ServerEvent> {
    let dir = root.join(&id);
    ensure!(
        !dir.is_symlink() && dir.join("server.env").is_file(),
        "Proyecto inválido"
    );
    let temp = tempfile::tempdir()?;
    let staged = temp.path().join("packwiz");
    stage(&dir.join("packwiz"), &staged).await?;
    let bin = crate::system::packwiz::ensure().await?;
    crate::system::packwiz::refresh(&staged).await?;
    let path = temp.path().join("modpack.mrpack");
    let mut cmd = tokio::process::Command::new(bin);
    cmd.args(["modrinth", "export", "-o"])
        .arg(&path)
        .current_dir(&staged)
        .kill_on_drop(true)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let exit = tokio::time::timeout(std::time::Duration::from_secs(180), cmd.status())
        .await
        .context("Tiempo de exportación agotado")??;
    ensure!(
        exit.success(),
        "Packwiz no pudo exportar. Revisá las descargas y las versiones."
    );
    ensure!(
        path.metadata()?.len() <= protocol::MAX_LOCAL_PACK as u64,
        "El pack supera 40 MiB"
    );
    let data_base64 = STANDARD.encode(fs::read(path).await?);
    if let Some((hours, uses)) = invitation {
        return tokio::task::spawn_blocking(move || {
            crate::invites::share(data_base64, hours, uses)
        })
        .await?
        .map_err(anyhow::Error::msg);
    }
    Ok(ServerEvent::ProjectFile { id, data_base64 })
}

#[cfg(test)]
mod tests {
    use super::*;
    async fn fixture() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("prueba/packwiz");
        fs::create_dir_all(dir.join("mods")).await.unwrap();
        fs::write(root.path().join("prueba/server.env"), "RUNTIME=pack_only")
            .await
            .unwrap();
        fs::write(dir.join("pack.toml"),"name='Prueba'\nversion='1.0'\npack-format='packwiz:1.1.0'\n[versions]\nminecraft='1.21.1'\nfabric='0.16.14'\n").await.unwrap();
        fs::write(dir.join("mods/local.jar"), "ejemplo")
            .await
            .unwrap();
        fs::write(
            dir.join("mods/servidor.pw.toml"),
            "name='secreto'\nfilename='privado.jar'\nside='server'\n[download]\n",
        )
        .await
        .unwrap();
        root
    }
    #[tokio::test]
    async fn excluye_servidor_y_ajustes() {
        let root = fixture().await;
        let dest = root.path().join("copia");
        stage(&root.path().join("prueba/packwiz"), &dest)
            .await
            .unwrap();
        assert!(dest.join("mods/local.jar").exists());
        assert!(!dest.join("server.env").exists() && !dest.join("mods/servidor.pw.toml").exists());
    }
    #[tokio::test]
    #[ignore = "Requiere Packwiz local"]
    async fn exportacion_real_manager() {
        let root = fixture().await;
        crate::system::packwiz::init(root.path());
        let ServerEvent::ProjectFile { data_base64, .. } =
            export(root.path(), "prueba".into(), None).await.unwrap()
        else {
            panic!()
        };
        let mut zip = lumineria_common::mrpack::open_pack(std::io::Cursor::new(
            STANDARD.decode(&data_base64).unwrap(),
        ))
        .unwrap();
        let index = lumineria_common::mrpack::read_index(&mut zip).unwrap();
        assert_eq!(
            lumineria_common::mrpack::parse_index(&index, |_| true)
                .unwrap()
                .0
                .mc_version,
            "1.21.1"
        );
        assert!(zip.by_name("overrides/mods/local.jar").is_ok());
        let web = root.path().join("web");
        crate::invites::enable(root.path(), &web).unwrap();
        let ServerEvent::PackInvite { code, .. } =
            export(root.path(), "prueba".into(), Some((1, 1)))
                .await
                .unwrap()
        else {
            panic!()
        };
        let (first, second) = tokio::join!(
            crate::invites::redeem(code.clone()),
            crate::invites::redeem(code)
        );
        assert_ne!(first.status().is_success(), second.status().is_success());
        let ok = if first.status().is_success() {
            first
        } else {
            second
        };
        let bytes = axum::body::to_bytes(ok.into_body(), protocol::MAX_LOCAL_PACK)
            .await
            .unwrap();
        let mut redeemed =
            lumineria_common::mrpack::open_pack(std::io::Cursor::new(bytes)).unwrap();
        assert!(redeemed.by_name("overrides/mods/local.jar").is_ok());
        // Simula un almacén con espacio para exactamente una copia más.
        crate::invites::share(data_base64.clone(), 1, 1).unwrap();
        let occupied = std::fs::read_dir(root.path().join(".invitaciones"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.extension().is_some_and(|ext| ext == "mrpack"))
            .unwrap();
        let size = occupied.metadata().unwrap().len();
        std::fs::OpenOptions::new()
            .write(true)
            .open(occupied)
            .unwrap()
            .set_len(256 * 1024 * 1024 - size)
            .unwrap();
        let share = |pack| tokio::task::spawn_blocking(move || crate::invites::share(pack, 1, 1));
        let (a, b) = tokio::join!(share(data_base64.clone()), share(data_base64));
        let results = [a.unwrap(), b.unwrap()];
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        assert!(results
            .iter()
            .any(|r| matches!(r,Err(e) if e.contains("Sin espacio"))));
        assert_eq!(std::fs::read_dir(web).unwrap().count(), 0);
    }
}
