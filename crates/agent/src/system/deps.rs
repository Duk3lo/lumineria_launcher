use anyhow::{bail, Context, Result};
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::process::Command as SyncCommand;

const REQUIRED_COMMANDS: &[(&str, &str)] = &[
    ("podman", "podman"),
    ("jq", "jq"),
    ("curl", "curl"),
    ("python3", "python3"),
    ("unzip", "unzip"),
    ("rsync", "rsync"),
    ("ssh", "openssh-client"),
];

pub fn find_in_path(cmd: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    std::env::split_paths(&path_var).find_map(|dir| {
        let candidate = dir.join(format!("{cmd}{}", std::env::consts::EXE_SUFFIX));
        candidate.is_file().then_some(candidate)
    })
}

#[derive(Debug, Clone, Copy)]
enum PackageManager {
    Apt,
    Dnf,
    Pacman,
}

/// Nombre del paquete en cada distro; `REQUIRED_COMMANDS` usa los de Debian.
fn package_name(pm: PackageManager, pkg: &str) -> &str {
    match (pm, pkg) {
        (PackageManager::Dnf, "openssh-client") => "openssh-clients",
        (PackageManager::Pacman, "openssh-client") => "openssh",
        (PackageManager::Pacman, "python3") => "python",
        _ => pkg,
    }
}

fn detect_package_manager() -> Result<PackageManager> {
    if find_in_path("apt-get").is_some() {
        return Ok(PackageManager::Apt);
    }
    if find_in_path("dnf").is_some() {
        return Ok(PackageManager::Dnf);
    }
    if find_in_path("pacman").is_some() {
        return Ok(PackageManager::Pacman);
    }

    let hint = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    bail!(
        "No reconozco un gestor de paquetes soportado (apt/dnf/pacman) en esta distro.\n{}",
        hint.lines().next().unwrap_or("")
    )
}

pub async fn check_and_maybe_install(install: bool) -> Result<()> {
    let mut missing = Vec::new();

    for (cmd, pkg) in REQUIRED_COMMANDS {
        match find_in_path(cmd) {
            Some(path) => tracing::info!("✔ {cmd} -> {}", path.display()),
            None => {
                tracing::warn!("✘ {cmd} no encontrado");
                missing.push(*pkg);
            }
        }
    }

    // 👇 movido afuera, calculado una sola vez para toda la función
    let is_tty = std::io::stdin().is_terminal();
    let sudo_cmd = if is_tty { "sudo" } else { "pkexec" };

    if !missing.is_empty() {
        if !install {
            bail!("Faltan estos paquetes: {}", missing.join(", "));
        }

        if is_tty {
            print!(
                "¿Instalar {} vía el gestor de paquetes oficial del sistema? [y/N] ",
                missing.join(", ")
            );
            std::io::stdout().flush().ok();
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer)?;
            if !answer.trim().eq_ignore_ascii_case("y") {
                println!("Cancelado, no se instaló nada.");
                return Ok(());
            }
        }

        let pm = detect_package_manager()?;
        install_packages(pm, sudo_cmd, &missing)?;
    } else {
        println!("Todas las dependencias de sistema están presentes.");
    }

    let packwiz_path = super::packwiz::ensure().await?;
    tracing::info!("Binario listo en: {}", packwiz_path.display());

    let pm = detect_package_manager()?;
    ensure_web_server(sudo_cmd, pm).await?;

    Ok(())
}

fn install_packages(pm: PackageManager, sudo_cmd: &str, packages: &[&str]) -> Result<()> {
    if matches!(pm, PackageManager::Apt) {
        let status = SyncCommand::new(sudo_cmd)
            .args(["apt-get", "update", "-qq"])
            .status()
            .context("no pude ejecutar apt-get update")?;
        if !status.success() {
            bail!("apt-get update falló");
        }
    }

    let mut args: Vec<String> = match pm {
        PackageManager::Apt => vec!["apt-get".into(), "install".into(), "-y".into()],
        PackageManager::Dnf => vec!["dnf".into(), "install".into(), "-y".into()],
        // Sin `-y`: sincronizar sin actualizar todo deja Arch en un estado parcial.
        PackageManager::Pacman => vec![
            "pacman".into(),
            "-S".into(),
            "--needed".into(),
            "--noconfirm".into(),
        ],
    };
    args.extend(packages.iter().map(|p| package_name(pm, p).to_string()));

    tracing::info!("Ejecutando: {} {}", sudo_cmd, args.join(" "));
    let status = SyncCommand::new(sudo_cmd)
        .args(&args)
        .status()
        .context(format!("no pude invocar {}", sudo_cmd))?;

    if !status.success() {
        bail!("La instalación falló (código {:?})", status.code());
    }

    println!("Paquetes instalados correctamente.");
    Ok(())
}

async fn ensure_web_server(sudo_cmd: &str, pm: PackageManager) -> Result<()> {
    // 1. ¿Ya hay algo activo en el puerto 80? (Apache o Nginx)
    let active = ["apache2", "httpd", "nginx"].into_iter().find(|service| {
        SyncCommand::new("systemctl")
            .args(["is-active", "--quiet", service])
            .status()
            .is_ok_and(|s| s.success())
    });

    if let Some(service) = active {
        println!("✔ Ya hay un servidor web activo ({service}), no instalo nada.");
    } else if matches!(pm, PackageManager::Pacman) {
        // El nginx de Arch no sirve /var/www/html sin configurarlo a mano.
        println!(
            "No hay servidor web activo. En Arch no instalo nginx: usa la publicación \
             HTTPS integrada o configura tu servidor web para servir /var/www/html."
        );
    } else {
        println!("No hay servidor web activo. Instalando nginx...");
        install_packages(pm, sudo_cmd, &["nginx"])?;

        let status = SyncCommand::new(sudo_cmd)
            .args(["systemctl", "enable", "--now", "nginx"])
            .status()
            .context("no pude habilitar nginx")?;
        if !status.success() {
            bail!("systemctl enable --now nginx falló");
        }
    }

    // 2. Asegurar que tu usuario pueda escribir en /var/www/html sin sudo
    //    (evita el problema de sudo sin TTY dentro de publish.sh)
    let user = std::env::var("USER").context("no pude leer $USER")?;
    let status = SyncCommand::new(sudo_cmd)
        .args(["mkdir", "-p", "/var/www/html"])
        .status()
        .context("no pude crear /var/www/html")?;
    if !status.success() {
        bail!("mkdir de /var/www/html falló");
    }
    // `usuario:` toma su grupo principal, que no siempre se llama igual.
    let status = SyncCommand::new(sudo_cmd)
        .args(["chown", "-R", &format!("{user}:"), "/var/www/html"])
        .status()
        .context("no pude ajustar permisos de /var/www/html")?;
    if !status.success() {
        bail!("chown sobre /var/www/html falló");
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_names_follow_the_distro() {
        assert_eq!(package_name(PackageManager::Pacman, "python3"), "python");
        assert_eq!(
            package_name(PackageManager::Pacman, "openssh-client"),
            "openssh"
        );
        assert_eq!(
            package_name(PackageManager::Dnf, "openssh-client"),
            "openssh-clients"
        );
        assert_eq!(
            package_name(PackageManager::Apt, "openssh-client"),
            "openssh-client"
        );
        assert_eq!(package_name(PackageManager::Pacman, "podman"), "podman");
    }
}
