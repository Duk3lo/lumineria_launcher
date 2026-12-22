use crate::pathguard;
use anyhow::{ensure, Context, Result};
use lumineria_common::{
    bridge::{self, Bridge, Mode},
    moddeps,
};
use std::{
    fs,
    io::{BufReader, Write},
    path::{Path, PathBuf},
};

#[tauri::command]
pub async fn prepare_bridge(
    app: tauri::AppHandle,
    id: String,
    enabled: bool,
    preflight: bool,
) -> Result<(), String> {
    pathguard::validate_id(&id)?;
    prepare(pathguard::app_base_dir(&app), id, enabled, preflight)
        .await
        .map_err(|e| format!("Puente de eventos: {e:#}"))
}

async fn prepare(base: PathBuf, id: String, enabled: bool, preflight: bool) -> Result<()> {
    let profiles = super::profiles::load_profiles(base.to_string_lossy().into_owned())
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let p = &profiles[&id];
    ensure!(
        p["is_official"] == true && p["is_local"] != true,
        "Solo se admiten packs oficiales"
    );
    let spec: Bridge = serde_json::from_value(p["bridge"].clone())?;
    let mc = p["mc_version"].as_str().context("Falta la versión")?;
    let loader = p["loader_name"].as_str().context("Falta el cargador")?;
    let active = spec.mode == Mode::Required || (spec.mode == Mode::Optional && enabled);
    let instance = base.join("instances").join(id);
    let mods = instance.join("mods");
    for path in [base.join("instances"), instance, mods.clone()] {
        ensure!(
            !path.is_symlink(),
            "No se admiten enlaces en la ruta de la instancia"
        );
    }
    pathguard::ensure_within(&mods, std::slice::from_ref(&base)).map_err(anyhow::Error::msg)?;
    if !active {
        if !preflight && mods.is_dir() {
            reconcile(&mods, None, loader)?;
        }
        return Ok(());
    }
    bridge::filename(mc, loader)?;
    let hash = &spec.sha256;
    ensure!(
        hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()),
        "Falta la huella válida del puente"
    );
    let cache = base.join("puentes");
    ensure!(!cache.is_symlink(), "Caché de puentes inválida");
    let file = cache.join(hash);
    let bytes = if matches_hash(&file, hash)? {
        fs::read(file)?
    } else {
        let url = reqwest::Url::parse(p["packwiz_url"].as_str().context("Falta la URL del pack")?)?
            .join(&format!("../images/puente-{hash}.jar"))?;
        ensure!(url.scheme() == "https", "El puente requiere HTTPS");
        let mut response = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(45))
            .redirect(reqwest::redirect::Policy::none())
            .build()?
            .get(url)
            .send()
            .await
            .map_err(|e| e.without_url())?;
        ensure!(
            response.status().is_success(),
            "Descarga fallida (HTTP {})",
            response.status()
        );
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| e.without_url())? {
            ensure!(
                bytes.len() + chunk.len() <= bridge::LIMIT,
                "Puente demasiado grande"
            );
            bytes.extend_from_slice(&chunk);
        }
        ensure!(
            bridge::validate(&bytes, mc, loader)? == *hash,
            "La huella del puente no coincide"
        );
        fs::create_dir_all(&cache)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&cache)?;
        tmp.write_all(&bytes)?;
        tmp.persist(file)?;
        bytes
    };
    if !preflight {
        ensure!(
            bridge::validate(&bytes, mc, loader)? == *hash,
            "Puente inválido"
        );
        fs::create_dir_all(&mods)?;
        let loader = loader.to_owned();
        tokio::task::spawn_blocking(move || {
            reconcile(&mods, Some((&spec.sha256, &bytes)), &loader)
        })
        .await??;
    }
    Ok(())
}

fn matches_hash(path: &Path, hash: &str) -> Result<bool> {
    if !path.try_exists()? {
        return Ok(false);
    }
    let meta = path.symlink_metadata()?;
    Ok(meta.is_file()
        && meta.len() <= bridge::LIMIT as u64
        && bridge::digest(&fs::read(path)?) == hash)
}

fn reconcile(mods: &Path, wanted: Option<(&str, &[u8])>, loader: &str) -> Result<()> {
    let mut old = Vec::new();
    let mut found = false;
    let mut fabric_api = false;
    for entry in fs::read_dir(mods)? {
        let path = entry?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if !name.to_ascii_lowercase().ends_with(".jar") {
            continue;
        }
        if let Some(hash) = name
            .strip_prefix("lumineria-puente-")
            .and_then(|s| s.strip_suffix(".jar"))
        {
            ensure!(
                matches_hash(&path, hash)?,
                "El puente gestionado fue modificado. Revisá la carpeta mods."
            );
            if wanted.is_none_or(|(h, _)| h != hash) {
                old.push(path);
                continue;
            }
        }
        let Some((hash, _)) = wanted else { continue };
        ensure!(!path.is_symlink(), "Revisá los enlaces en mods");
        if let Some(info) = moddeps::inspect_jar(BufReader::new(fs::File::open(&path)?), None) {
            fabric_api |= info.provides.contains("fabric-api");
            if info.provides.contains("lumineriabase") {
                ensure!(
                    !found && matches_hash(&path, hash)?,
                    "Ya hay otro Lumineria Base. Revisá mods antes de continuar."
                );
                found = true;
            }
        }
    }
    if let Some((hash, bytes)) = wanted {
        ensure!(
            fabric_api || !loader.eq_ignore_ascii_case("fabric"),
            "Falta Fabric API en el pack"
        );
        if !found {
            let mut tmp = tempfile::NamedTempFile::new_in(mods)?;
            tmp.write_all(bytes)?;
            tmp.persist_noclobber(mods.join(format!("lumineria-puente-{hash}.jar")))?;
        }
    }
    for path in old {
        fs::remove_file(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conserva_archivos_del_jugador() {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("personal.jar");
        fs::write(&user, b"personal").unwrap();
        let path = dir
            .path()
            .join(format!("lumineria-puente-{}.jar", bridge::digest(b"mod")));
        fs::write(&path, b"editado").unwrap();
        assert!(reconcile(dir.path(), None, "Forge").is_err());
        assert!(path.exists());
        fs::write(&path, b"mod").unwrap();
        reconcile(dir.path(), None, "Forge").unwrap();
        assert!(!path.exists() && user.exists());
    }
    #[test]
    #[ignore = "Requiere los cuatro JAR compilados"]
    fn sin_duplicados() {
        let root = PathBuf::from(std::env::var_os("LUM_BRIDGES").unwrap());
        for (mc, loader) in [
            ("1.20.1", "Forge"),
            ("1.21.1", "NeoForge"),
            ("1.20.1", "Fabric"),
            ("1.21.1", "Fabric"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let bytes = fs::read(root.join(bridge::filename(mc, loader).unwrap())).unwrap();
            let digest = bridge::digest(&bytes);
            let wanted = Some((digest.as_str(), bytes.as_slice()));
            if loader == "Fabric" {
                assert!(reconcile(dir.path(), wanted, loader).is_err());
                let source = root.parent().unwrap().join(if mc == "1.20.1" {
                    "instances/fabric20/mods"
                } else {
                    "instances/fabric21/mods"
                });
                let api = fs::read_dir(source)
                    .unwrap()
                    .flatten()
                    .find(|f| f.file_name().to_string_lossy().starts_with("fabric-api"))
                    .unwrap();
                fs::copy(api.path(), dir.path().join("api.jar")).unwrap();
            }
            for _ in 0..2 {
                reconcile(dir.path(), wanted, loader).unwrap();
            }
            fs::write(dir.path().join("manual.jar"), &bytes).unwrap();
            assert!(reconcile(dir.path(), wanted, loader).is_err());
            reconcile(dir.path(), None, loader).unwrap();
            assert!(dir.path().join("manual.jar").exists());
        }
    }
}

#[tokio::test]
async fn obligatorio_incompatible_se_detiene_antes_de_instalar() {
    let root = tempfile::tempdir().unwrap();
    let profile = serde_json::json!({"evento":{"is_official":true,"mc_version":"1.21.1","loader_name":"Vanilla","bridge":{"mode":"required","sha256":"a".repeat(64)}}});
    fs::write(root.path().join("profiles.json"), profile.to_string()).unwrap();
    let error = prepare(root.path().into(), "evento".into(), false, true)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("No hay puente"));
    assert!(!root.path().join("instances").exists());
    assert!(!root.path().join("puentes").exists());
}

#[tokio::test]
#[ignore = "Requiere las compilaciones de LumineriaMod"]
async fn sin_duplicados_en_cache_y_cambio_de_politica() {
    let root = tempfile::tempdir().unwrap();
    let jar = PathBuf::from(std::env::var_os("LUM_BRIDGES").unwrap())
        .join(bridge::filename("1.20.1", "Forge").unwrap());
    let bytes = fs::read(jar).unwrap();
    let hash = bridge::digest(&bytes);
    let cache = root.path().join("puentes");
    fs::create_dir(&cache).unwrap();
    fs::write(cache.join(&hash), bytes).unwrap();
    let managed = root
        .path()
        .join("instances/evento/mods")
        .join(format!("lumineria-puente-{hash}.jar"));
    for (mode, enabled, expected) in [
        ("required", false, true),
        ("optional", false, false),
        ("optional", true, true),
        ("disabled", true, false),
    ] {
        let profile = serde_json::json!({"evento":{"is_official":true,"mc_version":"1.20.1","loader_name":"Forge","bridge":{"mode":mode,"sha256":hash}}});
        fs::write(root.path().join("profiles.json"), profile.to_string()).unwrap();
        for preflight in [true, false] {
            prepare(root.path().into(), "evento".into(), enabled, preflight)
                .await
                .unwrap();
        }
        assert_eq!(managed.exists(), expected);
    }
}
