//! Convierte archivos de MultiMC y CurseForge al formato interno antes de instalar.
//! Solo conserva contenido del juego. Nunca importa comandos del lanzador de origen.
use super::user_mods::validation;
use crate::error::LauncherError;
use lumineria_common::mrpack;
use serde_json::{json, Value};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

type Result<T> = std::result::Result<T, LauncherError>;

fn zip_error(e: zip::result::ZipError) -> LauncherError {
    validation(format!("ZIP inválido — {e}"))
}

fn manifest(zip: &mut ZipArchive<File>, name: &str) -> Result<Value> {
    let entry = zip.by_name(name).map_err(zip_error)?;
    if entry.is_symlink() || entry.size() > mrpack::MAX_INDEX_BYTES {
        return Err(validation("Manifiesto inválido o demasiado grande."));
    }
    let mut raw = String::new();
    entry
        .take(mrpack::MAX_INDEX_BYTES + 1)
        .read_to_string(&mut raw)?;
    if raw.len() as u64 > mrpack::MAX_INDEX_BYTES {
        return Err(validation("Manifiesto demasiado grande."));
    }
    Ok(serde_json::from_str(&raw)?)
}

fn multimc(data: &Value) -> Result<Value> {
    if data["formatVersion"] != 1 {
        return Err(validation("Versión de MultiMC no admitida."));
    }
    let mut deps = json!({});
    for part in data["components"]
        .as_array()
        .ok_or_else(|| validation("Faltan componentes de MultiMC."))?
    {
        let key = match part["uid"].as_str() {
            Some("net.minecraft") => "minecraft",
            Some("net.minecraftforge") => "forge",
            Some("net.neoforged") | Some("net.neoforged.neoforge") => "neoforge",
            Some("net.fabricmc.fabric-loader") => "fabric-loader",
            Some(
                "org.lwjgl3" | "org.lwjgl" | "net.fabricmc.intermediary" | "net.minecraft.java",
            ) => continue,
            _ => {
                return Err(validation(
                    "El ZIP exige componentes de MultiMC no compatibles.",
                ))
            }
        };
        if deps.get(key).is_some() {
            return Err(validation("Componente de MultiMC repetido."));
        }
        deps[key] = part["version"].clone();
    }
    Ok(deps)
}

fn curseforge(data: &Value) -> Result<(Value, Vec<String>)> {
    if data["manifestType"] != "minecraftModpack" || data["manifestVersion"] != 1 {
        return Err(validation("Manifiesto de CurseForge no compatible."));
    }
    let mc = &data["minecraft"];
    let mut deps = json!({"minecraft":mc["version"]});
    let loaders = mc["modLoaders"]
        .as_array()
        .ok_or_else(|| validation("Faltan los cargadores."))?;
    if !loaders.is_empty() {
        let id = loaders
            .iter()
            .find(|l| l["primary"] == true)
            .or_else(|| loaders.first())
            .and_then(|l| l["id"].as_str())
            .ok_or_else(|| validation("Falta el cargador de CurseForge."))?;
        let (loader, version) = id
            .split_once('-')
            .ok_or_else(|| validation("Versión de cargador inválida."))?;
        let key = match loader {
            "forge" | "neoforge" => loader,
            "fabric" => "fabric-loader",
            _ => return Err(validation("Cargador no compatible.")),
        };
        deps[key] = json!(version);
    }
    let files = data["files"]
        .as_array()
        .ok_or_else(|| validation("Falta la lista de archivos."))?;
    if files.len() > mrpack::MAX_INDEX_FILES {
        return Err(validation("Demasiados archivos."));
    }
    let mut pending = vec![];
    for file in files {
        let number = |k: &str| {
            file[k]
                .as_u64()
                .filter(|v| *v > 0)
                .ok_or_else(|| validation("Identificador inválido en CurseForge."))
        };
        let project = number("projectID")?;
        let version = number("fileID")?;
        let kind = if file["required"] == false {
            "Opcional"
        } else {
            "Requerido"
        };
        pending.push(format!(
            "{kind} — https://www.curseforge.com/projects/{project} · archivo {version}"
        ));
    }
    Ok((deps, pending))
}

fn allowed(rel: &str) -> bool {
    let Some((dir, file)) = rel.split_once('/') else {
        return false;
    };
    match dir {
        "mods" => file.ends_with(".jar") || file.ends_with(".jar.disabled"),
        "resourcepacks" | "shaderpacks" => {
            file.ends_with(".zip") || file.ends_with(".zip.disabled")
        }
        "config" => mrpack::server_config(rel),
        _ => false,
    }
}

pub(super) fn convert(src: &Path, dest: &Path) -> Result<()> {
    let mut archive = mrpack::open_pack(File::open(src)?).map_err(validation)?;
    let mut manifests = vec![];
    for name in archive.file_names() {
        let name = name.map_err(zip_error)?;
        if matches!(
            name.rsplit('/').next(),
            Some("mmc-pack.json" | "manifest.json")
        ) && name.matches('/').count() <= 1
        {
            manifests.push(name.into_owned());
        }
    }
    if manifests.len() != 1 {
        return Err(validation(
            "Elegí un ZIP con un único manifiesto de MultiMC o CurseForge.",
        ));
    }
    let name = &manifests[0];
    let base = name
        .rsplit_once('/')
        .map_or(String::new(), |(p, _)| format!("{p}/"));
    let data = manifest(&mut archive, name)?;
    let (deps, prefixes, pending) = if name.ends_with("mmc-pack.json") {
        (
            multimc(&data)?,
            vec![format!("{base}.minecraft/"), format!("{base}minecraft/")],
            vec![],
        )
    } else {
        let (deps, pending) = curseforge(&data)?;
        let folder = data["overrides"].as_str().unwrap_or("overrides");
        mrpack::safe_relative(folder).map_err(validation)?;
        (deps, vec![format!("{base}{folder}/")], pending)
    };
    let title = data["name"]
        .as_str()
        .or_else(|| src.file_stem()?.to_str())
        .unwrap_or("Importado");
    let index=json!({"formatVersion":1,"game":"minecraft","name":title,"versionId":data["version"].as_str().unwrap_or("local"),
        "dependencies":deps,"files":[],"pending":pending}).to_string();
    mrpack::parse_index(&index, |_| true).map_err(validation)?;
    let mut out = ZipWriter::new(File::create_new(dest)?);
    let options = SimpleFileOptions::default();
    out.start_file("modrinth.index.json", options)
        .map_err(zip_error)?;
    out.write_all(index.as_bytes())?;
    let mut remaining = mrpack::MAX_OVERRIDE_BYTES;
    for prefix in prefixes {
        mrpack::for_each_override(&mut archive, &prefix, |rel, is_dir, input| {
            if is_dir || !allowed(rel) {
                return Ok(());
            }
            out.start_file(format!("overrides/{rel}"), options)
                .map_err(|e| e.to_string())?;
            mrpack::copy_limited(input, &mut out, &mut remaining)
        })
        .map_err(validation)?;
    }
    if !pending.is_empty() {
        out.start_file("overrides/descargas-curseforge.txt", options)
            .map_err(zip_error)?;
        out.write_all(pending.join("\n").as_bytes())?;
    }
    if out.finish().map_err(zip_error)?.metadata()?.len() > mrpack::MAX_PACK_BYTES {
        return Err(validation("El contenido supera el límite del pack."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multimc_omite_cuentas_mundos_y_comandos() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("ejemplo.zip");
        let dest = tmp.path().join("normalizado");
        let mut zip = ZipWriter::new(File::create(&src).unwrap());
        zip.start_file("demo/mmc-pack.json", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(br#"{"formatVersion":1,"components":[{"uid":"net.minecraft","version":"1.20.1"},{"uid":"net.fabricmc.fabric-loader","version":"0.16.0"}]}"#).unwrap();
        for name in [
            "demo/instance.cfg",
            "demo/.minecraft/accounts.json",
            "demo/.minecraft/saves/mundo.dat",
            "demo/.minecraft/mods/luz.jar",
        ] {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
        }
        zip.finish().unwrap();
        convert(&src, &dest).unwrap();
        let mut pack = mrpack::open_pack(File::open(dest).unwrap()).unwrap();
        assert_eq!(pack.len(), 2);
        assert!(pack.index_for_name("overrides/mods/luz.jar").is_some());
        let (info, _) =
            mrpack::parse_index(&mrpack::read_index(&mut pack).unwrap(), |_| true).unwrap();
        assert_eq!(info.loader, "fabric");
    }
    #[test]
    fn curseforge_muestra_descargas_y_rechaza_ids_invalidos() {
        let mut manifest = json!({"manifestType":"minecraftModpack","manifestVersion":1,
        "minecraft":{"version":"1.20.1","modLoaders":[{"id":"forge-47.4.32","primary":true}]},"files":[{"projectID":10,"fileID":20}]});
        let (deps, missing) = curseforge(&manifest).unwrap();
        assert_eq!(deps["forge"], "47.4.32");
        assert!(missing[0].contains("projects/10"));
        manifest["files"][0]["fileID"] = json!(-1);
        assert!(curseforge(&manifest).is_err());
    }
}
