//! Exportación selectiva. Solo se consultan las firmas de los archivos elegidos.
use crate::{error::LauncherError, net, pathguard};
use lumineria_common::{moddeps, mrpack};
use serde_json::{json, Value};
use sha2::{Digest, Sha512};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use tauri_plugin_dialog::DialogExt;
use zip::write::SimpleFileOptions;

type Result<T> = std::result::Result<T, LauncherError>;

fn invalid(e: impl ToString) -> LauncherError {
    LauncherError::Validation(e.to_string())
}

fn inventory(root: &Path) -> Result<BTreeMap<String, PathBuf>> {
    let mut files = BTreeMap::new();
    let mut pending = vec![
        "mods".to_string(),
        "resourcepacks".into(),
        "shaderpacks".into(),
        "config".into(),
    ];
    let mut visited = 0;
    while let Some(folder) = pending.pop() {
        let path = root.join(&folder);
        if !path.try_exists()? || !path.symlink_metadata()?.is_dir() {
            continue;
        }
        for entry in fs::read_dir(path)? {
            visited += 1;
            if visited > mrpack::MAX_ZIP_ENTRIES {
                return Err(invalid("Demasiadas entradas en la instancia."));
            }
            let entry = entry?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let rel = format!("{folder}/{name}");
            mrpack::safe_relative(&rel).map_err(invalid)?;
            let kind = entry.file_type()?;
            if kind.is_dir() && folder.starts_with("config") {
                pending.push(rel);
                continue;
            }
            if folder.starts_with("config")
                && [
                    "password",
                    "token",
                    "account",
                    "secret",
                    "credential",
                    "session",
                    "apikey",
                    "api_key",
                ]
                .iter()
                .any(|term| rel.to_lowercase().contains(term))
            {
                continue;
            }
            let allowed = match folder.as_str() {
                "mods" => name.ends_with(".jar"),
                "resourcepacks" | "shaderpacks" => name.ends_with(".zip"),
                _ => ["toml", "json", "json5", "cfg", "properties", "yaml", "yml"]
                    .contains(&name.rsplit('.').next().unwrap_or_default()),
            };
            if allowed && kind.is_file() {
                files.insert(rel, entry.path());
            }
        }
    }
    Ok(files)
}

fn root(app: &tauri::AppHandle, instance_dir: &str) -> Result<PathBuf> {
    pathguard::ensure_within_str(instance_dir, &pathguard::allowed_roots(app)).map_err(invalid)
}

#[tauri::command(async)]
pub fn preview_pack(app: tauri::AppHandle, instance_dir: String) -> Result<Vec<String>> {
    Ok(inventory(&root(&app, &instance_dir)?)?
        .into_keys()
        .collect())
}

#[derive(serde::Deserialize)]
pub struct Selection {
    version: String,
    name: String,
    dependencies: BTreeMap<String, String>,
    paths: Vec<String>,
    #[serde(default)]
    urls: BTreeMap<String, String>,
    lookup: bool,
    embed: bool,
    client: Vec<String>,
}

fn index(selection: &Selection, files: Vec<Value>) -> Result<String> {
    if selection.version.is_empty()
        || selection.version.len() > 40
        || !selection
            .version
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-_+".contains(&c))
    {
        return Err(invalid(
            "Versión inválida. Usá letras, números, puntos o guiones.",
        ));
    }
    if selection.name.trim().is_empty() || selection.name.chars().count() > 80 {
        return Err(invalid("El nombre debe tener entre 1 y 80 caracteres."));
    }
    let text = json!({"formatVersion":1, "game":"minecraft", "versionId":selection.version,
        "name":selection.name,"dependencies":selection.dependencies,"files":files})
    .to_string();
    mrpack::parse_index(&text, |_| true).map_err(invalid)?;
    Ok(text)
}

struct Selected {
    rel: String,
    path: PathBuf,
    hash: String,
    size: u64,
}

fn collect(root: &Path, selection: &Selection) -> Result<(Vec<Selected>, Vec<String>)> {
    let mut available = inventory(root)?;
    let mut files = vec![];
    let mut jars = vec![];
    let mut total = 0;
    let (info, _) = mrpack::parse_index(&index(selection, vec![])?, |_| true).map_err(invalid)?;
    for rel in &selection.paths {
        let path = available
            .remove(rel)
            .ok_or_else(|| invalid("Archivo no disponible o repetido."))?;
        let size = path.metadata()?.len();
        if size > mrpack::MAX_FILE_BYTES || total + size > mrpack::MAX_TOTAL_BYTES {
            return Err(invalid("Selección demasiado grande."));
        }
        total += size;
        let mut hash = String::new();
        if !rel.starts_with("config/") && selection.lookup && !selection.urls.contains_key(rel) {
            let mut digest = Sha512::new();
            let mut input = File::open(&path)?.take(size + 1);
            let mut chunk = [0u8; 65536];
            loop {
                let n = input.read(&mut chunk)?;
                if n == 0 {
                    break;
                }
                digest.update(&chunk[..n]);
            }
            hash = hex::encode(digest.finalize());
        }
        if rel.starts_with("mods/") {
            if let Some(jar) = moddeps::inspect_jar(
                std::io::BufReader::new(File::open(&path)?),
                Some(&info.loader),
            ) {
                jars.push(jar);
            }
        }
        files.push(Selected {
            rel: rel.clone(),
            path,
            hash,
            size,
        });
    }
    Ok((
        files,
        moddeps::missing_dependencies(&jars).into_keys().collect(),
    ))
}

async fn links(files: &[Selected]) -> Result<BTreeMap<String, Value>> {
    let mut result = BTreeMap::new();
    let hashes: Vec<_> = files
        .iter()
        .map(|f| &f.hash)
        .filter(|s| !s.is_empty())
        .collect();
    for batch in hashes.chunks(100) {
        let response = net::http_client()
            .post("https://api.modrinth.com/v2/version_files")
            .header("User-Agent", "Lumineria (launcher)")
            .timeout(std::time::Duration::from_secs(15))
            .json(&json!({"hashes":batch,"algorithm":"sha512"}))
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|_| LauncherError::Network(
                "No se pudo consultar Modrinth. Podés desmarcar la consulta para una copia local.".into()
            ))?;
        let versions: BTreeMap<String, Value> = response.json().await.map_err(invalid)?;
        for (hash, version) in versions {
            if let Some(file) = version["files"].as_array().and_then(|all| {
                all.iter().find(|f| {
                    f["hashes"]["sha512"] == hash
                        && f["hashes"]["sha1"].is_string()
                        && f["url"].as_str().and_then(mrpack::modrinth_ids).is_some()
                })
            }) {
                result.insert(hash, file.clone());
            }
        }
    }
    Ok(result)
}

fn write_pack(
    out: File,
    selection: &Selection,
    files: &[Selected],
    links: &BTreeMap<String, Value>,
) -> Result<Vec<String>> {
    let mut zip = zip::ZipWriter::new(out);
    let mut entries = vec![];
    let mut embedded = vec![];
    let mut remaining = mrpack::MAX_OVERRIDE_BYTES;
    for file in files {
        let client = selection.client.contains(&file.rel)
            || file.rel.starts_with("resourcepacks/")
            || file.rel.starts_with("shaderpacks/");
        let manual;
        let link = if let Some(url) = selection.urls.get(&file.rel) {
            let parsed = reqwest::Url::parse(url).map_err(invalid)?;
            if !mrpack::is_allowed_url(url)
                || parsed.query().is_some()
                || parsed.fragment().is_some()
                || !parsed.path().to_ascii_lowercase().ends_with(".jar")
                || !file.rel.starts_with("mods/")
            {
                return Err(invalid(format!("{} necesita un enlace HTTPS público y directo a un JAR de GitHub, GitLab o Modrinth.", file.rel)));
            }
            let mut sha1 = sha1::Sha1::new();
            let mut sha512 = Sha512::new();
            let mut input = File::open(&file.path)?.take(file.size + 1);
            let mut buffer = [0; 65536];
            let mut size = 0;
            loop {
                let n = input.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                size += n as u64;
                sha1.update(&buffer[..n]);
                sha512.update(&buffer[..n]);
            }
            if size != file.size {
                return Err(invalid("Cambió el tamaño del mod seleccionado."));
            }
            manual = json!({"url":url,"hashes":{"sha1":hex::encode(sha1.finalize()), "sha512":hex::encode(sha512.finalize())}});
            Some(&manual)
        } else {
            links.get(&file.hash)
        };
        if let Some(link) = link {
            entries.push(json!({"path":file.rel,"downloads":[link["url"]],"hashes":link["hashes"],
                "fileSize":file.size,"env":{"client":"required","server":if client {"unsupported"} else {"required"}}}));
        } else {
            if !file.rel.starts_with("config/") {
                if !selection.embed {
                    return Err(invalid(format!("Sin ficha de Modrinth para {}. Quitalo o autorizá incluir archivos locales.", file.rel)));
                }
                embedded.push(file.rel.clone());
            }
            if !file.path.symlink_metadata()?.is_file() {
                return Err(invalid("Cambió la selección."));
            }
            let prefix = if client {
                "client-overrides"
            } else {
                "overrides"
            };
            zip.start_file(
                format!("{prefix}/{}", file.rel),
                SimpleFileOptions::default(),
            )
            .map_err(invalid)?;
            mrpack::copy_limited(&mut File::open(&file.path)?, &mut zip, &mut remaining)
                .map_err(invalid)?;
        }
    }
    zip.start_file("modrinth.index.json", SimpleFileOptions::default())
        .map_err(invalid)?;
    zip.write_all(index(selection, entries)?.as_bytes())?;
    if zip.finish().map_err(invalid)?.metadata()?.len() > mrpack::MAX_PACK_BYTES {
        return Err(invalid("El .mrpack supera los 512 MiB."));
    }
    Ok(embedded)
}

static LAST_EXPORT: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

#[tauri::command]
pub fn open_export_folder() -> Result<()> {
    let folder = LAST_EXPORT
        .lock()
        .map_err(invalid)?
        .clone()
        .ok_or_else(|| invalid("Primero guardá un modpack."))?;
    if !folder.is_dir() {
        return Err(invalid("La carpeta ya no existe."));
    }
    open::that(folder)?;
    Ok(())
}

#[tauri::command]
pub async fn export_pack(
    app: tauri::AppHandle,
    instance_dir: String,
    selection: Selection,
) -> Result<Value> {
    let root = root(&app, &instance_dir)?;
    let Some(dest) = app
        .dialog()
        .file()
        .add_filter("Modrinth", &["mrpack"])
        .set_file_name("modpack.mrpack")
        .blocking_save_file()
    else {
        return Ok(Value::Null);
    };
    let path = dest.into_path().map_err(invalid)?.with_extension("mrpack");
    let stage =
        |label: &str| tauri::Emitter::emit(&app, "pack-export-stage", label).map_err(invalid);
    stage("Revisando los archivos y sus dependencias…")?;
    let (selection, files, missing) = tokio::task::spawn_blocking(move || {
        let (files, missing) = collect(&root, &selection)?;
        Ok::<_, LauncherError>((selection, files, missing))
    })
    .await
    .map_err(invalid)??;
    if selection.lookup {
        stage("Buscando coincidencias en Modrinth…")?;
    }
    let links = links(&files).await?;
    stage("Guardando el archivo .mrpack…")?;
    tokio::task::spawn_blocking(move || {
        let out = File::create_new(&path)?;
        match write_pack(out, &selection, &files, &links) {
            Ok(embedded) => {
                *LAST_EXPORT.lock().map_err(invalid)? = path.parent().map(Path::to_owned);
                Ok(json!({"filename":path.file_name().and_then(|s|s.to_str()),"total":files.len(),"linked":files.iter().filter(|file|selection.urls.contains_key(&file.rel) || links.contains_key(&file.hash)).count(),"embedded": embedded,"missing":missing}))
            },
            Err(e) => {
                fs::remove_file(path)?;
                Err(e)
            }
        }
    })
    .await
    .map_err(invalid)?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection() -> Selection {
        Selection {
            name: "Cielo".into(),
            version: "1.0.0".into(),
            dependencies: BTreeMap::from([
                ("minecraft".into(), "1.21.1".into()),
                ("fabric-loader".into(), "0.16.0".into()),
            ]),
            paths: vec![],
            urls: BTreeMap::new(),
            lookup: false,
            embed: false,
            client: vec![],
        }
    }

    #[test]
    fn version_personalizada() {
        let mut selected = selection();
        selected.version = "2.3.1-beta".into();
        let json: Value = serde_json::from_str(&index(&selected, vec![]).unwrap()).unwrap();
        assert_eq!(json["versionId"], "2.3.1-beta");
        selected.version = "../".into();
        assert!(index(&selected, vec![]).is_err());
    }

    #[test]
    fn copia_selectiva_se_reimporta_sin_archivos_privados() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for name in [
            "config/a.toml",
            "config/.env",
            "config/accounts.json",
            "config/api_key.properties",
            "accounts.json",
            "saves/mundo.dat",
            "mods/a.jar.disabled",
            "shaderpacks/luz.zip",
        ] {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"abc").unwrap();
        }
        let mut s = selection();
        s.paths = inventory(root).unwrap().into_keys().collect();
        assert_eq!(s.paths, ["config/a.toml", "shaderpacks/luz.zip"]);
        let (files, _) = collect(root, &s).unwrap();
        let out = root.join("pack.mrpack");
        assert!(write_pack(File::create(&out).unwrap(), &s, &files, &BTreeMap::new()).is_err());
        s.embed = true;
        write_pack(File::create(&out).unwrap(), &s, &files, &BTreeMap::new()).unwrap();
        let mut zip = mrpack::open_pack(File::open(out).unwrap()).unwrap();
        let (info, _) =
            mrpack::parse_index(&mrpack::read_index(&mut zip).unwrap(), |_| true).unwrap();
        assert_eq!(info.loader, "fabric");
        let dest = root.join("nueva");
        super::super::modpack::extract_overrides(&mut zip, &dest, 1024).unwrap();
        for path in s.paths {
            assert_eq!(fs::read(dest.join(path)).unwrap(), b"abc");
        }
        assert!(!dest.join("accounts.json").exists());
    }

    #[test]
    fn enlace_individual_exporta_firmas_sin_incrustar() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("mods")).unwrap();
        fs::write(root.join("mods/a.jar"), b"abc").unwrap();
        let mut s = selection();
        s.paths.push("mods/a.jar".into());
        let url = "https://github.com/estudio/mod/releases/download/v1/a.jar";
        s.urls.insert("mods/a.jar".into(), url.into());
        let (files, _) = collect(root, &s).unwrap();
        let out = root.join("ejemplo.mrpack");
        assert!(
            write_pack(File::create(&out).unwrap(), &s, &files, &BTreeMap::new())
                .unwrap()
                .is_empty()
        );
        let mut zip = mrpack::open_pack(File::open(&out).unwrap()).unwrap();
        assert_eq!(zip.len(), 1);
        let (_, entries) =
            mrpack::parse_index(&mrpack::read_index(&mut zip).unwrap(), |_| true).unwrap();
        assert_eq!(entries[0].downloads, [url]);
        assert_eq!(
            entries[0].hashes.sha512,
            hex::encode(Sha512::digest(b"abc"))
        );
        assert_eq!(
            entries[0].hashes.sha1,
            hex::encode(sha1::Sha1::digest(b"abc"))
        );
        s.urls
            .insert("mods/a.jar".into(), "http://example.com/a.jar".into());
        assert!(write_pack(File::create(out).unwrap(), &s, &files, &BTreeMap::new()).is_err());
    }

    #[test]
    fn pack_vacio_y_enlaces_del_agente() {
        let mut s = selection();
        assert!(index(&s, vec![]).is_ok());
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("mods")).unwrap();
        fs::write(dir.path().join("mods/a.jar"), b"abc").unwrap();
        s.paths.push("mods/a.jar".into());
        s.client = s.paths.clone();
        s.lookup = true;
        let (files, _) = collect(dir.path(), &s).unwrap();
        let hash = &files[0].hash;
        let links = BTreeMap::from([(
            hash.clone(),
            json!({"url":"https://cdn.modrinth.com/data/AAAA/versions/BBBB/a.jar","hashes":{"sha512":hash,"sha1":"a"}}),
        )]);
        let out = dir.path().join("pack.mrpack");
        write_pack(File::create(&out).unwrap(), &s, &files, &links).unwrap();
        let mut zip = mrpack::open_pack(File::open(out).unwrap()).unwrap();
        let (_, entries) =
            mrpack::parse_index(&mrpack::read_index(&mut zip).unwrap(), |_| true).unwrap();
        assert!(!entries[0].server_supported());
        assert_eq!(
            mrpack::modrinth_ids(&entries[0].downloads[0]),
            Some(("AAAA", "BBBB"))
        );
        s.paths.push("../x".into());
        assert!(collect(dir.path(), &s).is_err());
    }
}
