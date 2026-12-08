//! Validación de rutas e identificadores que llegan desde el webview o desde
//! el catálogo remoto (`modpacks.json`).
//!
//! Cualquier comando que escriba, borre, abra o ejecute algo a partir de una
//! ruta recibida por IPC debe pasarla antes por [`ensure_within`] con las
//! raíces permitidas ([`allowed_roots`]).

use std::path::{Component, Path, PathBuf};

use tauri::Manager;

/// Longitud máxima de un identificador (nombre de un único componente de ruta).
const MAX_ID_LEN: usize = 128;

/// Directorio base de datos del launcher. Misma lógica que `get_default_path`.
pub fn app_base_dir(app: &tauri::AppHandle) -> PathBuf {
    app.path().app_local_data_dir().unwrap_or_else(|_| {
        std::env::current_dir()
            .unwrap_or_default()
            .join("LumineriaData")
    })
}

/// Raíces dentro de las cuales el webview puede operar: el directorio de
/// datos del launcher y el `.minecraft` del sistema (instancias locales).
pub fn allowed_roots(app: &tauri::AppHandle) -> Vec<PathBuf> {
    vec![
        app_base_dir(app),
        PathBuf::from(crate::instance::profiles::get_minecraft_default_path()),
    ]
}

/// Valida un identificador que se va a usar como un único componente de ruta
/// (clave de modpack, `version_id`...). Rechaza vacíos, `.`/`..`, separadores,
/// `:` (unidades y ADS en Windows), caracteres de control y nombres largos.
pub fn validate_id(id: &str) -> Result<(), String> {
    let invalid = |motivo: &str| Err(format!("Identificador no válido ({motivo}): {id:?}"));
    if id.is_empty() {
        return invalid("vacío");
    }
    if id.len() > MAX_ID_LEN {
        return invalid("demasiado largo");
    }
    if id == "." || id.contains("..") {
        return invalid("contiene '..'");
    }
    if id
        .chars()
        .any(|c| matches!(c, '/' | '\\' | ':') || c.is_control())
    {
        return invalid("contiene separadores o caracteres de control");
    }
    if id.trim() != id {
        return invalid("espacios al inicio o al final");
    }
    Ok(())
}

pub use lumineria_common::mrpack::safe_relative;

/// Resuelve una ruta absoluta sin `..` a su forma canónica aunque no exista
/// todavía: canonicaliza el ancestro existente más profundo y le añade el
/// resto de componentes.
fn resolve(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err(format!("La ruta debe ser absoluta: {}", path.display()));
    }
    if path
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(format!(
            "La ruta no puede contener '..': {}",
            path.display()
        ));
    }

    let mut existing = path.to_path_buf();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    loop {
        match existing.canonicalize() {
            Ok(canon) => {
                let mut out = canon;
                for part in tail.iter().rev() {
                    out.push(part);
                }
                return Ok(out);
            }
            Err(_) => {
                let name = existing
                    .file_name()
                    .ok_or_else(|| format!("No se pudo resolver la ruta: {}", path.display()))?
                    .to_os_string();
                tail.push(name);
                if !existing.pop() {
                    return Err(format!("No se pudo resolver la ruta: {}", path.display()));
                }
            }
        }
    }
}

/// Comprueba que `path` queda dentro de alguna de `roots` (tras resolver
/// enlaces simbólicos en la parte existente) y devuelve la ruta resuelta.
pub fn ensure_within(path: &Path, roots: &[PathBuf]) -> Result<PathBuf, String> {
    let resolved = resolve(path)?;
    for root in roots.iter().filter(|r| r.is_absolute()) {
        if let Ok(root) = resolve(root) {
            if resolved.starts_with(&root) {
                return Ok(resolved);
            }
        }
    }
    Err(format!(
        "Ruta fuera de los directorios del launcher: {}",
        path.display()
    ))
}

/// Atajo para rutas recibidas como `String` desde el webview.
pub fn ensure_within_str(path: &str, roots: &[PathBuf]) -> Result<PathBuf, String> {
    ensure_within(Path::new(path), roots)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "lumineria-pathguard-{}-{}",
                name,
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            TempDir(dir.canonicalize().unwrap())
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn acepta_rutas_existentes_y_futuras_dentro_de_la_raiz() {
        let t = TempDir::new("dentro");
        let base = t.0.join("base");
        fs::create_dir_all(base.join("instances")).unwrap();
        let roots = vec![base.clone()];

        assert_eq!(ensure_within(&base, &roots).unwrap(), base);
        assert!(ensure_within(&base.join("instances"), &roots).is_ok());
        let futura = base.join("instances").join("nuevo").join("mods");
        assert_eq!(ensure_within(&futura, &roots).unwrap(), futura);
    }

    #[test]
    fn acepta_raiz_que_aun_no_existe() {
        let t = TempDir::new("raiz-futura");
        let base = t.0.join("todavia-no");
        let roots = vec![base.clone()];
        assert!(ensure_within(&base.join("installers").join("x.jar"), &roots).is_ok());
    }

    #[test]
    fn rechaza_parent_dir() {
        let t = TempDir::new("parent");
        let base = t.0.join("base");
        fs::create_dir_all(&base).unwrap();
        let roots = vec![base.clone()];
        assert!(ensure_within(&base.join("..").join("fuera"), &roots).is_err());
        assert!(ensure_within(&base.join("instances").join("..").join(".."), &roots).is_err());
    }

    #[test]
    fn rechaza_absolutas_externas_y_hermanos_con_prefijo() {
        let t = TempDir::new("externa");
        let base = t.0.join("base");
        let hermano = t.0.join("base-malo");
        fs::create_dir_all(&base).unwrap();
        fs::create_dir_all(&hermano).unwrap();
        let roots = vec![base.clone()];
        assert!(ensure_within(&hermano, &roots).is_err());
        assert!(ensure_within(&hermano.join("x"), &roots).is_err());
        assert!(ensure_within(&t.0, &roots).is_err());
    }

    #[test]
    fn rechaza_rutas_relativas() {
        let t = TempDir::new("relativa");
        let roots = vec![t.0.clone()];
        assert!(ensure_within(Path::new("instances/x"), &roots).is_err());
        assert!(ensure_within(Path::new("java"), &roots).is_err());
    }

    #[test]
    fn ignora_raices_relativas() {
        let roots = vec![PathBuf::from(".minecraft")];
        let abs = std::env::temp_dir().join("lo-que-sea");
        assert!(ensure_within(&abs, &roots).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rechaza_symlink_que_escapa() {
        let t = TempDir::new("symlink");
        let base = t.0.join("base");
        let fuera = t.0.join("fuera");
        fs::create_dir_all(&base).unwrap();
        fs::create_dir_all(&fuera).unwrap();
        std::os::unix::fs::symlink(&fuera, base.join("enlace")).unwrap();
        let roots = vec![base.clone()];
        assert!(ensure_within(&base.join("enlace"), &roots).is_err());
        assert!(ensure_within(&base.join("enlace").join("nuevo.jar"), &roots).is_err());
    }

    #[test]
    fn rutas_relativas_de_paquete() {
        for ok in ["mods/a.jar", "config/x/y.toml", "options.txt", ".hidden/a"] {
            assert!(safe_relative(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "mods/../../x",
            "./x",
            "a//b",
            "C:/Windows",
            "c:evil",
            "..\\x",
            "\\\\server\\x",
            "mods/.. /x",
            "mods/x.",
            "a\0b",
        ] {
            assert!(safe_relative(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn ids_validos() {
        for id in [
            "lumineria_survival",
            "1.20.1",
            "1.20.1-forge-47.2.0",
            "neoforge-21.1.86",
            "fabric-loader-0.15.11-1.20.1",
            "Mi Pack",
        ] {
            assert!(validate_id(id).is_ok(), "{id}");
        }
    }

    #[test]
    fn ids_invalidos() {
        for id in [
            "",
            ".",
            "..",
            "../x",
            "a..b",
            "a/b",
            "a\\b",
            "/etc",
            "C:",
            "C:\\Windows",
            "a\nb",
            "a\0b",
            "\u{7f}",
            " x",
            "x ",
        ] {
            assert!(validate_id(id).is_err(), "{id:?}");
        }
        assert!(validate_id(&"a".repeat(MAX_ID_LEN + 1)).is_err());
    }
}
