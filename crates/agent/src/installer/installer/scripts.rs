//! Scripts de arranque (`start.sh`) que dejan los instaladores.

use anyhow::Result;
use std::path::Path;
use tokio::fs;

async fn write_launch_script(dest_dir: &Path, content: &str) -> Result<()> {
    let path = dest_dir.join("start.sh");
    fs::write(&path, content).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&path).await?.permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).await?;
    }
    Ok(())
}

/// Final común de los scripts: cierre ordenado del servidor al detener el contenedor.
///
/// Al recibir TERM/INT se manda el comando de parada por la consola de Minecraft (guarda el
/// mundo y escribe los logs de cierre). Además hay que seguir esperando: `wait` vuelve en
/// cuanto llega una señal atrapada, y si el script terminara ahí, PID 1 saldría y el
/// contenedor mataría a Java a mitad del apagado.
fn shutdown_tail(stop_command: &str) -> String {
    format!(
        "trap 'echo {stop_command} >&3' TERM INT\n\
        wait \"$child\"\n\
        while kill -0 \"$child\" 2>/dev/null; do wait \"$child\"; done\n"
    )
}

pub async fn write_start_script(
    dest_dir: &Path,
    server_type: &str,
    min_ram: &str,
    max_ram: &str,
    jar_name: &str,
) -> Result<()> {
    let (launch, stop_command) = if server_type == "velocity" {
        (
            format!("java -Xms{min_ram} -Xmx{max_ram} -jar {jar_name}"),
            "end",
        )
    } else {
        (
            format!("java -Xms{min_ram} -Xmx{max_ram} -jar {jar_name} nogui"),
            "stop",
        )
    };

    let script = format!(
        "#!/bin/sh\n\
        cd /data\n\
        # Sin el jar no hay nada que arrancar: se avisa y se sale con código 0 para que\n\
        # el contenedor no entre en bucle de reinicios.\n\
        if [ ! -f {jar_name} ]; then\n\
        echo \"Falta {jar_name}: usa Actualizaciones > Reparar para reinstalar el servidor.\"\n\
        exit 0\n\
        fi\n\
        rm -f /data/console.in\n\
        mkfifo /data/console.in\n\
        # Abrimos el fifo en modo lectura-escritura: así nunca llega EOF\n\
        # aunque no haya nadie escribiendo en ese momento.\n\
        exec 3<> /data/console.in\n\
        \n\
        {launch} <&3 &\n\
        child=$!\n\
        \n\
        {tail}",
        tail = shutdown_tail(stop_command)
    );
    write_launch_script(dest_dir, &script).await
}

pub async fn write_start_script_run_sh(dest_dir: &Path) -> Result<()> {
    let script = format!(
        "#!/bin/sh\n\
        cd /data\n\
        rm -f /data/console.in\n\
        mkfifo /data/console.in\n\
        exec 3<> /data/console.in\n\
        \n\
        sh run.sh nogui <&3 &\n\
        child=$!\n\
        \n\
        {tail}",
        tail = shutdown_tail("stop")
    );
    write_launch_script(dest_dir, &script).await
}

#[cfg(test)]
mod tests {
    use super::write_start_script;

    #[tokio::test]
    async fn el_script_avisa_y_sale_limpio_si_falta_el_jar() {
        let dir = std::env::temp_dir().join(format!("lum-script-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        write_start_script(&dir, "fabric", "1G", "2G", "fabric-server-launch.jar")
            .await
            .unwrap();
        let script = std::fs::read_to_string(dir.join("start.sh")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let check = script
            .find("[ ! -f fabric-server-launch.jar ]")
            .expect("comprobación del jar");
        assert!(
            check < script.find("mkfifo").unwrap(),
            "se comprueba antes de arrancar"
        );
        assert!(script.contains("exit 0"));
    }
}
