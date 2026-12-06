use crate::api::utils::EnvFile;
use crate::system::packwiz;
use protocol::ServerEvent;
use tokio::fs;
use tokio::sync::mpsc;

pub(crate) async fn ensure_packwiz_initialized(
    dest_dir: &std::path::Path,
    pack_dir: &std::path::Path,
    packwiz_bin: &std::path::Path,
    id: &str,
    tx: &mpsc::UnboundedSender<ServerEvent>,
) -> anyhow::Result<()> {
    if pack_dir.join("pack.toml").exists() {
        create_default_dirs(dest_dir, pack_dir).await;
        apply_defaults(dest_dir, pack_dir, packwiz_bin, id, tx).await;
        return Ok(());
    }
    tokio::fs::create_dir_all(pack_dir).await?;
    let _ = tx.send(ServerEvent::PackwizLog {
        id: id.to_string(),
        line: "⚠️ No se encontró un modpack. Auto-inicializando...".into(),
    });
    let env_path = dest_dir.join("server.env");
    let env_data = fs::read_to_string(&env_path).await.unwrap_or_default();
    let env = EnvFile::parse(&env_data);
    let mc_version = env.get("MC_VERSION").unwrap_or("1.21.1").to_string();
    let server_type = env.get("SERVER_TYPE").unwrap_or("fabric").to_string();

    let (loader, packwiz_mc_version): (&str, String) = match server_type.as_str() {
        "paper" => ("paper", mc_version.clone()),
        "velocity" => ("none", "1.21.1".to_string()),
        "folia" => ("paper", mc_version.clone()),
        other => (other, mc_version.clone()),
    };

    // Sin versión explícita, packwiz elige la última, que puede no ser la del servidor.
    let mut loader_args = Vec::new();
    if let Some(build) = env.get("ENGINE_BUILD").filter(|b| !b.is_empty()) {
        if matches!(loader, "neoforge" | "forge" | "fabric") {
            let build = build
                .strip_prefix(&format!("{mc_version}-"))
                .unwrap_or(build);
            loader_args = vec![format!("--{loader}-version"), build.to_string()];
        }
    }

    let output = tokio::process::Command::new(packwiz_bin)
        .args([
            "init",
            "--name",
            id,
            "--author",
            "Lumineria",
            "--mc-version",
            &packwiz_mc_version,
            "--modloader",
            loader,
            "-y",
        ])
        .args(&loader_args)
        .current_dir(pack_dir)
        .output()
        .await?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim()
        } else {
            stdout.trim()
        };
        anyhow::bail!("No pude inicializar packwiz para '{}': {}", id, detail);
    }
    create_default_dirs(dest_dir, pack_dir).await;
    apply_defaults(dest_dir, pack_dir, packwiz_bin, id, tx).await;
    Ok(())
}

/// Instala una sola vez lo que cada tipo de servidor necesita siempre (p. ej. Fabric API).
/// Queda anotado en `.defaults_aplicados` para respetar que luego se quite a propósito.
async fn apply_defaults(
    dest_dir: &std::path::Path,
    pack_dir: &std::path::Path,
    packwiz_bin: &std::path::Path,
    id: &str,
    tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let marker = dest_dir.join(".defaults_aplicados");
    if marker.exists() {
        return;
    }
    let env_data = fs::read_to_string(dest_dir.join("server.env"))
        .await
        .unwrap_or_default();
    let env = EnvFile::parse(&env_data);
    let defaults = super::dependencies::defaults_for(env.get("SERVER_TYPE").unwrap_or("fabric"));
    super::dependencies::install_missing(packwiz_bin, pack_dir, id, &defaults, tx).await;
    let _ = fs::write(marker, "").await;
}

/// Carpetas base del pack según el tipo de servidor, para que solo haya que soltar
/// lo que haga falta. Si ya existen no se toca nada.
pub(crate) fn default_pack_dirs(server_type: &str) -> &'static [&'static str] {
    match server_type {
        "paper" | "folia" | "velocity" => &["plugins"],
        _ => &["mods", "config", "resourcepacks", "shaderpacks"],
    }
}

async fn create_default_dirs(dest_dir: &std::path::Path, pack_dir: &std::path::Path) {
    let env_data = fs::read_to_string(dest_dir.join("server.env"))
        .await
        .unwrap_or_default();
    let env = EnvFile::parse(&env_data);
    let server_type = env.get("SERVER_TYPE").unwrap_or("fabric");
    for name in default_pack_dirs(server_type) {
        // Es una mejora de comodidad: si falla, el pack sigue funcionando.
        let _ = fs::create_dir_all(pack_dir.join(name)).await;
    }
}

/// Localiza el binario de packwiz y deja el pack inicializado. Si algo falla lo
/// avisa al cliente y devuelve `None`.
pub(crate) async fn ensure_packwiz_ready(
    dest_dir: &std::path::Path,
    pack_dir: &std::path::Path,
    id: &str,
    tx: &mpsc::UnboundedSender<ServerEvent>,
) -> Option<std::path::PathBuf> {
    let packwiz_bin = match packwiz::ensure().await {
        Ok(bin) => bin,
        Err(e) => {
            let _ = tx.send(ServerEvent::Error {
                message: e.to_string(),
            });
            return None;
        }
    };
    if let Err(e) = ensure_packwiz_initialized(dest_dir, pack_dir, &packwiz_bin, id, tx).await {
        let _ = tx.send(ServerEvent::PackwizLog {
            id: id.to_string(),
            line: format!("❌ {}", e),
        });
        return None;
    }
    Some(packwiz_bin)
}

/// Reindexa tras un cambio que ya está hecho en disco: si falla se avisa en el
/// log del pack, pero la operación no se da por perdida.
pub(crate) async fn refresh_or_warn(
    pack_dir: &std::path::Path,
    id: &str,
    tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let line = match packwiz::refresh(pack_dir).await {
        Ok(log) => log,
        Err(e) => format!("⚠️ El índice del pack no se actualizó: {e}"),
    };
    if !line.is_empty() {
        let _ = tx.send(ServerEvent::PackwizLog {
            id: id.to_string(),
            line,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::default_pack_dirs;

    #[test]
    fn carpetas_base_segun_tipo() {
        assert_eq!(default_pack_dirs("paper"), &["plugins"]);
        assert_eq!(default_pack_dirs("velocity"), &["plugins"]);
        assert!(default_pack_dirs("neoforge").contains(&"mods"));
        assert!(default_pack_dirs("fabric").contains(&"shaderpacks"));
    }
}
