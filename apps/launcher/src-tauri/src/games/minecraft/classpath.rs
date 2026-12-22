use crate::error::LauncherError;
use serde_json::Value;
use std::path::Path;

use crate::net;

pub fn os_matches(rule_os: &Value) -> bool {
    match rule_os["name"].as_str() {
        Some("windows") => cfg!(target_os = "windows"),
        Some("osx") => cfg!(target_os = "macos"),
        Some("linux") => cfg!(target_os = "linux"),
        _ => true,
    }
}

pub fn library_allowed(lib: &Value) -> bool {
    let rules = match lib["rules"].as_array() {
        Some(r) => r,
        None => return true,
    };
    let mut allowed = false;
    for rule in rules {
        let action_allow = rule["action"].as_str() == Some("allow");
        let matches_os = rule.get("os").map(os_matches).unwrap_or(true);
        if matches_os {
            allowed = action_allow;
        }
    }
    allowed
}

pub fn maven_to_path(name: &str) -> String {
    let parts: Vec<&str> = name.split(':').collect();
    if parts.len() < 3 {
        return name.replace(':', "/");
    }
    let group = parts[0].replace('.', "/");
    let (artifact, version) = (parts[1], parts[2]);
    let classifier = parts.get(3).map(|c| format!("-{}", c)).unwrap_or_default();
    format!(
        "{}/{}/{}/{}-{}{}.jar",
        group, artifact, version, artifact, version, classifier
    )
}

pub fn build_classpath(instance_dir: &Path, version_json: &Value) -> Result<String, String> {
    let separator = if cfg!(target_os = "windows") {
        ";"
    } else {
        ":"
    };
    let mut jars = Vec::new();

    if let Some(libs) = version_json["libraries"].as_array() {
        for lib in libs {
            if !library_allowed(lib) {
                continue;
            }
            if let Some(path) = lib["downloads"]["artifact"]["path"].as_str() {
                jars.push(
                    instance_dir
                        .join("libraries")
                        .join(path)
                        .to_string_lossy()
                        .to_string(),
                );
            } else if let Some(name) = lib["name"].as_str() {
                jars.push(
                    instance_dir
                        .join("libraries")
                        .join(maven_to_path(name))
                        .to_string_lossy()
                        .to_string(),
                );
            }
        }
    }

    let main_class = version_json["mainClass"].as_str().unwrap_or("");
    let is_modular_loader = main_class.starts_with("cpw.mods.");

    if !is_modular_loader {
        if let Some(vanilla_id) = version_json["_vanillaId"].as_str() {
            let client_jar = instance_dir
                .join("versions")
                .join(vanilla_id)
                .join(format!("{}.jar", vanilla_id));
            if client_jar.exists() {
                jars.push(client_jar.to_string_lossy().to_string());
            }
        }
    }

    Ok(jars.join(separator))
}

pub async fn ensure_libraries(
    instance_dir: &std::path::Path,
    version_json: &Value,
    cancel: &std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<(), LauncherError> {
    let libs = match version_json["libraries"].as_array() {
        Some(l) => l,
        None => return Ok(()),
    };
    let client = net::download_client();

    // Primero se decide qué falta; luego se descarga en paralelo (como los assets).
    let mut pending = Vec::new();
    for lib in libs {
        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(LauncherError::Cancelled);
        }
        if !library_allowed(lib) {
            continue;
        }
        let Some((rel_path, dl_url)) = library_download(lib) else {
            continue;
        };
        let dest = instance_dir
            .join("libraries")
            .join(crate::pathguard::safe_relative(&rel_path).map_err(LauncherError::Validation)?);
        let sha1 = lib["downloads"]["artifact"]["sha1"]
            .as_str()
            .map(str::to_owned);
        if dest.try_exists()?
            && match &sha1 {
                Some(hash) => {
                    crate::hashutil::verify_bytes(&tokio::fs::read(&dest).await?, hash, "sha1")
                        .is_ok()
                }
                None => dest.metadata()?.len() > 0,
            }
        {
            continue;
        }
        pending.push((rel_path, dl_url, dest, sha1));
    }

    use futures_util::StreamExt;
    let results: Vec<Result<(), LauncherError>> = futures_util::stream::iter(pending)
        .map(|(rel_path, dl_url, dest, sha1)| {
            let client = client.clone();
            let cancel = cancel.clone();
            async move {
                if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                    return Err(LauncherError::Cancelled);
                }
                if let Some(parent) = dest.parent() {
                    tokio::fs::create_dir_all(parent).await?;
                }
                let resp = client.get(&dl_url).send().await.map_err(|e| {
                    LauncherError::Network(format!("Sin conexión al descargar {}: {}", rel_path, e))
                })?;
                if !resp.status().is_success() {
                    return Err(LauncherError::Network(format!(
                        "No se descargó {rel_path} (HTTP {}).",
                        resp.status()
                    )));
                }
                let bytes = resp.bytes().await?;
                if let Some(hash) = sha1 {
                    crate::hashutil::verify_bytes(&bytes, &hash, "sha1")
                        .map_err(LauncherError::Validation)?;
                }
                super::assets::write_atomic(&dest, &bytes).await?;
                Ok(())
            }
        })
        .buffer_unordered(16)
        .collect()
        .await;

    // Cancelar tiene prioridad sobre cualquier otro error.
    if results
        .iter()
        .any(|r| matches!(r, Err(LauncherError::Cancelled)))
    {
        return Err(LauncherError::Cancelled);
    }
    results.into_iter().collect::<Result<Vec<_>, _>>()?;
    Ok(())
}

/// Ruta relativa y URL de descarga de una librería, si tiene ambas.
fn library_download(lib: &Value) -> Option<(String, String)> {
    let mut rel_path = String::new();
    let mut dl_url = String::new();

    if let Some(artifact) = lib.get("downloads").and_then(|d| d.get("artifact")) {
        if let (Some(p), Some(u)) = (artifact["path"].as_str(), artifact["url"].as_str()) {
            if !u.is_empty() {
                rel_path = p.to_string();
                dl_url = u.to_string();
            }
        }
    } else if let Some(name) = lib["name"].as_str() {
        rel_path = maven_to_path(name);
        if let Some(url) = lib.get("url").and_then(|u| u.as_str()) {
            dl_url = format!("{}{}", url, rel_path);
        }
    }

    if rel_path.is_empty() || dl_url.is_empty() {
        None
    } else {
        Some((rel_path, dl_url))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn otro_os() -> &'static str {
        if cfg!(target_os = "linux") {
            "windows"
        } else {
            "linux"
        }
    }

    fn este_os() -> &'static str {
        if cfg!(target_os = "windows") {
            "windows"
        } else if cfg!(target_os = "macos") {
            "osx"
        } else {
            "linux"
        }
    }

    #[test]
    fn os_matches_distingue_sistemas() {
        assert!(os_matches(&json!({ "name": este_os() })));
        assert!(!os_matches(&json!({ "name": otro_os() })));
        assert!(os_matches(&json!({})));
    }

    #[test]
    fn library_sin_reglas_se_permite() {
        assert!(library_allowed(&json!({ "name": "a:b:1" })));
    }

    #[test]
    fn library_aplica_la_ultima_regla_que_coincide() {
        let lib = json!({ "rules": [
            { "action": "allow" },
            { "action": "disallow", "os": { "name": este_os() } }
        ]});
        assert!(!library_allowed(&lib));

        let lib = json!({ "rules": [
            { "action": "allow", "os": { "name": otro_os() } }
        ]});
        assert!(!library_allowed(&lib));

        let lib = json!({ "rules": [
            { "action": "allow", "os": { "name": este_os() } }
        ]});
        assert!(library_allowed(&lib));
    }

    #[test]
    fn library_download_usa_artifact_o_url_maven() {
        let a =
            json!({ "downloads": { "artifact": { "path": "a/a.jar", "url": "http://x/a.jar" } } });
        assert_eq!(
            library_download(&a),
            Some(("a/a.jar".into(), "http://x/a.jar".into()))
        );
        let b = json!({ "name": "g:i:2", "url": "http://m/" });
        assert_eq!(
            library_download(&b),
            Some(("g/i/2/i-2.jar".into(), "http://m/g/i/2/i-2.jar".into()))
        );
        assert_eq!(library_download(&json!({ "name": "g:i:2" })), None);
        assert_eq!(
            library_download(&json!({ "downloads": { "artifact": { "path": "p", "url": "" } } })),
            None
        );
    }

    #[test]
    fn maven_to_path_con_y_sin_clasificador() {
        assert_eq!(
            maven_to_path("org.lwjgl:lwjgl:3.3.1"),
            "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1.jar"
        );
        assert_eq!(
            maven_to_path("org.lwjgl:lwjgl:3.3.1:natives-linux"),
            "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1-natives-linux.jar"
        );
        assert_eq!(maven_to_path("raro:x"), "raro/x");
    }

    #[test]
    fn classpath_filtra_librerias_y_omite_jar_vanilla_en_loaders_modulares() {
        let dir = std::env::temp_dir().join(format!("lum_cp_{}", std::process::id()));
        let vjar = dir.join("versions/1.20.1/1.20.1.jar");
        std::fs::create_dir_all(vjar.parent().unwrap()).unwrap();
        std::fs::write(&vjar, b"x").unwrap();

        let mut v = json!({
            "mainClass": "net.minecraft.client.main.Main",
            "_vanillaId": "1.20.1",
            "libraries": [
                { "downloads": { "artifact": { "path": "a/a.jar" } } },
                { "name": "g.h:i:2" },
                { "name": "x:y:1", "rules": [{ "action": "allow", "os": { "name": otro_os() } }] }
            ]
        });
        let sep = if cfg!(target_os = "windows") {
            ";"
        } else {
            ":"
        };
        let cp = build_classpath(&dir, &v).unwrap();
        let partes: Vec<&str> = cp.split(sep).collect();
        assert_eq!(partes.len(), 3);
        assert!(partes[0].ends_with("a.jar"));
        assert!(partes[1].ends_with("i-2.jar"));
        assert!(partes[2].ends_with("1.20.1.jar"));

        v["mainClass"] = json!("cpw.mods.bootstraplauncher.BootstrapLauncher");
        let cp = build_classpath(&dir, &v).unwrap();
        assert_eq!(cp.split(sep).count(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[tokio::test]
async fn biblioteca_http_fallida_no_cuenta_como_instalada() {
    for response in [
        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 200\r\n\r\nparcial",
    ] {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", socket.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut stream, _) = socket.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            assert!(stream.read(&mut buf).await.unwrap() > 0);
            stream.write_all(response.as_bytes()).await.unwrap();
        });
        let dir = tempfile::tempdir().unwrap();
        let manifest = serde_json::json!({"libraries":[{"downloads":{"artifact":{"path":"broken.jar","url":url}}}]});
        assert!(ensure_libraries(dir.path(), &manifest, &Default::default())
            .await
            .is_err());
        assert!(!dir.path().join("libraries/broken.jar").exists());
    }
}
