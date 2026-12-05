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

pub async fn write_start_script(
    dest_dir: &Path,
    server_type: &str,
    min_ram: &str,
    max_ram: &str,
    jar_name: &str,
) -> Result<()> {
    let launch = if server_type == "velocity" {
        format!("java -Xms{min_ram} -Xmx{max_ram} -jar {jar_name}")
    } else {
        format!("java -Xms{min_ram} -Xmx{max_ram} -jar {jar_name} nogui")
    };

    let script = format!(
        "#!/bin/sh\n\
        cd /data\n\
        rm -f /data/console.in\n\
        mkfifo /data/console.in\n\
        # Abrimos el fifo en modo lectura-escritura: así nunca llega EOF\n\
        # aunque no haya nadie escribiendo en ese momento.\n\
        exec 3<> /data/console.in\n\
        \n\
        {launch} <&3 &\n\
        child=$!\n\
        \n\
        # PID 1 en un contenedor ignora SIGTERM por defecto salvo que\n\
        # instale un handler propio. Lo reenviamos al proceso real para\n\
        # que Java pueda apagarse de forma prolija en vez de esperar\n\
        # el timeout completo y recibir un SIGKILL.\n\
        trap 'kill -TERM \"$child\" 2>/dev/null' TERM INT\n\
        \n\
        wait \"$child\"\n"
    );
    write_launch_script(dest_dir, &script).await
}

pub async fn write_start_script_run_sh(dest_dir: &Path) -> Result<()> {
    let script = "#!/bin/sh\n\
        cd /data\n\
        rm -f /data/console.in\n\
        mkfifo /data/console.in\n\
        exec 3<> /data/console.in\n\
        \n\
        sh run.sh nogui <&3 &\n\
        child=$!\n\
        \n\
        trap 'kill -TERM \"$child\" 2>/dev/null' TERM INT\n\
        \n\
        wait \"$child\"\n";
    write_launch_script(dest_dir, script).await
}
