use std::path::{Path, PathBuf};

pub mod deps;
mod go_toolchain;
pub mod packwiz;

/// Ruta completa de una carpeta que existe, sin el prefijo `\\?\` que añade
/// `canonicalize` en Windows: ni Go ni `cmd` (`run.bat`) lo entienden.
pub fn absolute_root(path: &Path) -> std::io::Result<PathBuf> {
    Ok(plain_path(&path.canonicalize()?))
}

fn plain_path(path: &Path) -> PathBuf {
    match path.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
        Some(rest) if rest.get(1..2) == Some(":") => PathBuf::from(rest),
        _ => path.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
