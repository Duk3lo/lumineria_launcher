//! Dependencias por defecto y dependencias declaradas por los mods.
//!
//! packwiz resuelve solo las dependencias de lo que se añade desde Modrinth o CurseForge,
//! pero no las de un `.jar` propio. Aquí se leen del `fabric.mod.json` y se instalan desde
//! Modrinth buscando el proyecto por su slug exacto (`--project-id`), nunca por búsqueda
//! aproximada, para no instalar un mod que se llame parecido.

use lumineria_common::modinfo::{jar_dependencies, FABRIC_DEFAULT};
use protocol::ServerEvent;
use std::collections::BTreeSet;
use std::path::Path;
use tokio::sync::mpsc;

fn is_installed(pack_dir: &Path, slug: &str) -> bool {
    ["mods", "plugins", "."].iter().any(|folder| {
        pack_dir
            .join(folder)
            .join(format!("{slug}.pw.toml"))
            .exists()
    })
}

async fn add_from_modrinth(bin: &Path, pack_dir: &Path, slug: &str) -> Result<String, String> {
    let out = tokio::process::Command::new(bin)
        .args(["modrinth", "add", "--project-id", slug, "-y"])
        .current_dir(pack_dir)
        .output()
        .await
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout);
    let err = String::from_utf8_lossy(&out.stderr);
    if out.status.success() {
        Ok(text.lines().last().unwrap_or("").trim().to_string())
    } else {
        Err(format!("{} {}", text.trim(), err.trim()).trim().to_string())
    }
}

/// Instala las dependencias que falten. Un fallo no cancela nada: se avisa en el log
/// con el nombre exacto de lo que hay que añadir a mano.
pub(super) async fn install_missing(
    bin: &Path,
    pack_dir: &Path,
    id: &str,
    slugs: &[String],
    tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let log = |line: String| {
        let _ = tx.send(ServerEvent::PackwizLog {
            id: id.to_string(),
            line,
        });
    };
    for slug in slugs.iter().filter(|s| !is_installed(pack_dir, s)) {
        match add_from_modrinth(bin, pack_dir, slug).await {
            Ok(line) => log(format!("➕ Dependencia '{slug}': {line}")),
            Err(_) => log(format!(
                "⚠️ El mod necesita '{slug}' y no está en Modrinth con ese nombre: añádelo a mano (CurseForge o enlace directo)."
            )),
        }
    }
}

/// Lo que se instala siempre según el tipo de servidor.
pub(super) fn defaults_for(server_type: &str) -> Vec<String> {
    match server_type {
        "fabric" => vec![FABRIC_DEFAULT.to_string()],
        _ => Vec::new(),
    }
}

/// Ruta del `.pw.toml` más el nombre de archivo y la URL que declara.
struct PackEntry {
    /// Dónde estaría el jar dentro del servidor (carpeta del `.pw.toml` + `filename`).
    server_rel: std::path::PathBuf,
    url: Option<String>,
}

fn pack_entries(pack_dir: &Path) -> Vec<PackEntry> {
    let mut found = Vec::new();
    let mut pending = vec![pack_dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            if !path.to_string_lossy().ends_with(".pw.toml") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Ok(doc) = text.parse::<toml::Table>() else {
                continue;
            };
            let Some(filename) = doc.get("filename").and_then(|f| f.as_str()) else {
                continue;
            };
            if !filename.ends_with(".jar") {
                continue;
            }
            let folder = path
                .parent()
                .and_then(|p| p.strip_prefix(pack_dir).ok())
                .unwrap_or(Path::new(""));
            found.push(PackEntry {
                server_rel: folder.join(filename),
                url: doc
                    .get("download")
                    .and_then(|d| d.get("url"))
                    .and_then(|u| u.as_str())
                    .map(str::to_string),
            });
        }
    }
    found
}

/// El jar de un mod del pack: del servidor si ya está sincronizado, si no descargado.
async fn jar_bytes(server_dir: &Path, entry: &PackEntry) -> Option<Vec<u8>> {
    if let Ok(bytes) = tokio::fs::read(server_dir.join(&entry.server_rel)).await {
        return Some(bytes);
    }
    let url = entry.url.as_deref()?;
    let response = crate::api::utils::http_client()
        .get(url)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    if response.content_length().unwrap_or(0) > 256 * 1024 * 1024 {
        return None;
    }
    Some(response.bytes().await.ok()?.to_vec())
}

/// Botón «Verificar dependencias»: lee los jars del pack e instala lo que les falte.
pub(crate) async fn verify_dependencies(
    state: &crate::api::state::AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
) {
    let tx = tx.clone();
    let root = state.root.clone();
    tokio::spawn(async move {
        let dest_dir = root.join(&id);
        let pack_dir = dest_dir.join("packwiz");
        let log = |line: String| {
            let _ = tx.send(ServerEvent::PackwizLog {
                id: id.clone(),
                line,
            });
        };
        let Some(bin) = super::init::ensure_packwiz_ready(&dest_dir, &pack_dir, &id, &tx).await
        else {
            return;
        };
        log("> Verificando dependencias del pack...".into());

        let env_data = tokio::fs::read_to_string(dest_dir.join("server.env"))
            .await
            .unwrap_or_default();
        let env = crate::api::utils::EnvFile::parse(&env_data);
        let mut slugs: BTreeSet<String> = defaults_for(env.get("SERVER_TYPE").unwrap_or("fabric"))
            .into_iter()
            .collect();

        let entries = pack_entries(&pack_dir);
        let mut unreadable = 0;
        for entry in &entries {
            match jar_bytes(&dest_dir, entry).await {
                Some(bytes) => slugs.extend(jar_dependencies(&bytes)),
                None => unreadable += 1,
            }
        }
        if unreadable > 0 {
            log(format!(
                "⚠️ No pude leer {unreadable} mod(s) (sin descargar o sin enlace): sus dependencias no se comprobaron."
            ));
        }
        let missing: Vec<String> = slugs
            .into_iter()
            .filter(|s| !is_installed(&pack_dir, s))
            .collect();
        if missing.is_empty() {
            log(format!(
                "✅ Todo en orden: {} mod(s) revisados, no falta ninguna dependencia.",
                entries.len()
            ));
        } else {
            install_missing(&bin, &pack_dir, &id, &missing, &tx).await;
            super::init::refresh_or_warn(&pack_dir, &id, &tx).await;
        }
        let mods = super::listing::collect_mods_with_sides(&pack_dir).await;
        let _ = tx.send(ServerEvent::PackwizModsList {
            quota: crate::github::pack_quota(&pack_dir)
                .map_err(|e| tracing::warn!("No se pudo calcular la cuota: {e}"))
                .ok(),
            id: id.clone(),
            mods,
        });
        let _ = tx.send(ServerEvent::Ack {
            ok: true,
            message: None,
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_fabric_lleva_fabric_api_por_defecto() {
        assert_eq!(defaults_for("fabric"), ["fabric-api"]);
        assert!(defaults_for("neoforge").is_empty());
    }
}
