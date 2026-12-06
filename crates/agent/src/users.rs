//! Claves personales para compartir un agente entre gente de confianza.
//! Se guardan en `<root>/users.json` solo como hash; la clave en claro se
//! muestra una única vez, al crearla. Todas tienen los mismos permisos.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};

const FILE: &str = "users.json";

#[derive(Serialize, Deserialize)]
struct User {
    name: String,
    token_sha256: String,
}

fn hash(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn path(root: &Path) -> PathBuf {
    root.join(FILE)
}

fn load(root: &Path) -> Result<Vec<User>> {
    match std::fs::read(path(root)) {
        Ok(data) => serde_json::from_slice(&data).context("users.json está dañado"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e).context("no pude leer users.json"),
    }
}

/// Escritura atómica, legible solo por el dueño del agente.
fn save(root: &Path, users: &[User]) -> Result<()> {
    let tmp = root.join(format!("{FILE}.tmp"));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(&tmp)?
        .write_all(&serde_json::to_vec_pretty(users)?)?;
    std::fs::rename(tmp, path(root))?;
    Ok(())
}

fn validate_name(name: &str) -> Result<()> {
    let valid = (1..=32).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !valid || name.eq_ignore_ascii_case("admin") {
        bail!("nombre inválido: '{name}' (1-32 letras, números, '-' o '_'; no 'admin')");
    }
    Ok(())
}

/// Crea la persona y devuelve su clave.
pub(crate) fn add(root: &Path, name: &str, token: String) -> Result<String> {
    validate_name(name)?;
    let mut users = load(root)?;
    if users.iter().any(|u| u.name.eq_ignore_ascii_case(name)) {
        bail!("ya existe '{name}'");
    }
    users.push(User {
        name: name.to_string(),
        token_sha256: hash(&token),
    });
    save(root, &users)?;
    Ok(token)
}

pub(crate) fn remove(root: &Path, name: &str) -> Result<()> {
    let mut users = load(root)?;
    let before = users.len();
    users.retain(|u| !u.name.eq_ignore_ascii_case(name));
    if users.len() == before {
        bail!("no existe '{name}'");
    }
    save(root, &users)
}

pub(crate) fn names(root: &Path) -> Result<Vec<String>> {
    Ok(load(root)?.into_iter().map(|u| u.name).collect())
}

/// Nombre de quien tiene esa clave. Se lee en cada consulta para que altas y
/// bajas valgan sin reiniciar; un archivo dañado no autoriza a nadie.
pub(crate) fn find(root: &Path, token: &str) -> Option<String> {
    let wanted = hash(token);
    match load(root) {
        Ok(users) => users
            .into_iter()
            .find(|u| u.token_sha256 == wanted)
            .map(|u| u.name),
        Err(e) => {
            tracing::error!("{e:#}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_work_until_the_person_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(find(root, "k1"), None);
        add(root, "ana", "k1".into()).unwrap();
        add(root, "beto", "k2".into()).unwrap();
        assert_eq!(find(root, "k1").as_deref(), Some("ana"));
        assert!(!std::fs::read_to_string(path(root)).unwrap().contains("k1"));
        remove(root, "ana").unwrap();
        assert_eq!(find(root, "k1"), None);
        assert_eq!(names(root).unwrap(), ["beto"]);
    }

    #[test]
    fn invalid_duplicate_and_unknown_names_fail() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(add(root, "../x", "k".into()).is_err());
        assert!(add(root, "", "k".into()).is_err());
        assert!(add(root, "Admin", "k".into()).is_err());
        add(root, "ana", "k".into()).unwrap();
        assert!(add(root, "ANA", "k2".into()).is_err());
        assert!(remove(root, "nadie").is_err());
    }
}
