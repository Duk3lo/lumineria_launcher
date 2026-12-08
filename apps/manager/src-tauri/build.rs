use std::{fs, io, path::Path};

/// Copia el frontend del launcher dentro del manager para que "Mi estudio" muestre
/// la página real como vista previa. La copia no se versiona.
fn copy_dir(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn main() {
    let launcher = Path::new("../../launcher/src");
    let preview = Path::new("../src/launcher-preview");
    println!("cargo:rerun-if-changed={}", launcher.display());
    // Se borra antes para que no queden archivos que el launcher ya no tiene.
    let _ = fs::remove_dir_all(preview);
    copy_dir(launcher, preview).expect("no se pudo copiar la vista previa del launcher");
    tauri_build::build()
}
