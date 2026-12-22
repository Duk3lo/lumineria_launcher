# Lumineria Manager

Workspace de Cargo con 3 crates:

- `crates/protocol` — tipos de mensajes compartidos (WebSocket, JSON vía serde).
  Sin lógica, solo structs/enums. Lo importan `agent` y `client/src-tauri`.
- `crates/agent` — binario que corre en el VPS (Oracle Cloud). Sin Tauri,
  sin GUI. Expone un WebSocket y por debajo llama a `podman` y a tus
  scripts ya existentes (`start-podman.sh`, `stop-podman.sh`,
  `restart-podman.sh`). **No reimplementa nada de eso.**
- `client/src-tauri` — tu app de escritorio (mismo patrón que el launcher
  que ya hiciste). Se conecta al agente por WebSocket a través de un
  túnel SSH.

Los tres compilaron y se probaron en este entorno excepto `client/src-tauri`,
que necesita el webview del sistema (webkit2gtk/WebView2/WKWebView) — eso
se compila en tu PC con `cargo tauri dev`, no en el VPS.

## 1. Compilar y probar el agente

```bash
cd crates/agent
cargo build --release
```

Comandos disponibles:

```bash
# Revisa que estén podman/jq/curl/python3/unzip.
./target/release/lumineria-agent check-deps

# Los instala (con confirmación) usando apt/dnf/pacman del sistema — nunca curl|bash.
./target/release/lumineria-agent check-deps --install

# Levanta el WebSocket. --root es la carpeta que contiene
# start-podman.sh, stop-podman.sh, restart-podman.sh y las carpetas
# de cada servidor (server.env adentro de cada una).
./target/release/lumineria-agent serve --root /home/tu-usuario/minecraft-network --bind 127.0.0.1:8080
```

`--bind` queda deliberadamente en loopback (`127.0.0.1`). El agente
**no debe** exponerse directo a internet — se llega a él solo vía túnel SSH.

### Servir los modpacks desde este mismo equipo (sin nginx ni VPS)

Con el destino de publicación "Local" (sin `--vps-ssh-host`), publicar copia
`modpacks.json`, las imágenes y cada pack en `--web-root` (por defecto
`<root>/public`). El agente puede servir esa carpeta él mismo en un listener
**separado** del WebSocket (que sigue en loopback):

```bash
./target/release/lumineria-agent serve \
  --root /home/tu-usuario/minecraft-network --bind 127.0.0.1:8080 \
  --public-bind 0.0.0.0:8443 \
  --acme-domain lumineria.duckdns.org --acme-email tu@correo.com
```

- `--acme-domain` activa HTTPS automático con Let's Encrypt (TLS-ALPN-01, en
  el mismo puerto). El certificado se guarda en `--acme-cache` (por defecto
  `<root>/.acme`). Usa `--acme-staging` para probar sin gastar el límite de
  Let's Encrypt (el certificado no será de confianza).
- Sin `--acme-domain` sirve HTTP plano: útil para pruebas en la LAN.
- La URL pública de los packs es `--domain`/`--public-url`; por defecto
  `https://<acme-domain>`.
- Los archivos públicos admiten GET y HEAD. No se listan carpetas ni se sirven archivos ocultos. El único POST de este servidor es `/v1/invitaciones` para el [canje de códigos temporales](launcher-modpacks.md#compartir-con-un-código-temporal). Mantené el canal de control separado.

En el router, redirige **externo 443 → 8443** (TCP) a este equipo y
**25565 → 25565** para Minecraft. Así el agente no necesita privilegios para
abrir el puerto 443, y Let's Encrypt valida el dominio entrando por el 443.
El dominio DuckDNS debe apuntar a la IP pública de casa.

Los `.jar` propios subidos al pack se sirven desde el propio pack
(`<pack>/_jars/...`) con su `.pw.toml`; su URL se fija al publicar.

### Alternativa: servir con nginx (VPS)

El servidor integrado es la opción recomendada. Usa nginx solo si las pruebas de
carga lo piden o si la VPS ya sirve otras webs. Publica por SSH
(`--vps-ssh-host`) y apunta `root` a la misma carpeta web de la VPS:

```nginx
server {
    listen 443 ssl;
    http2 on;                      # nginx 1.25.1+; antes: listen 443 ssl http2;
    server_name lumineria.duckdns.org;
    ssl_certificate     /etc/letsencrypt/live/lumineria.duckdns.org/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/lumineria.duckdns.org/privkey.pem;

    root /ruta/a/la/carpeta/web;
    autoindex off;
    disable_symlinks on;
    sendfile on;
    tcp_nopush on;

    location ~ /\. { return 404; } # sin archivos ocultos

    # Los índices cambian al republicar: revalidar siempre.
    location ~ \.(toml|json)$ {
        limit_except GET { deny all; }
        add_header Cache-Control "no-cache";
    }
    location / {
        limit_except GET { deny all; }
        add_header Cache-Control "public, max-age=3600";
    }
}
```

El certificado de este ejemplo se obtiene aparte (p. ej. con certbot). No
pongas nginx y `--public-bind` en el mismo puerto.

### Corrarlo como servicio (systemd)

Si el agente sirve la web directamente en el puerto 443, añade a `[Service]`
`AmbientCapabilities=CAP_NET_BIND_SERVICE` para no ejecutarlo como root.

```ini
# /etc/systemd/system/lumineria-agent.service
[Unit]
Description=Lumineria Manager Agent
After=network.target

[Service]
ExecStart=/ruta/a/lumineria-agent serve --root /home/tu-usuario/minecraft-network
Restart=on-failure
User=tu-usuario

[Install]
WantedBy=multi-user.target
```

## 2. Conectarte desde tu PC

Túnel LOCAL (lo iniciás vos, desde tu PC — no confundir con el `-R`
que usás para el envío de mods, que es reverso y para otro propósito):

```bash
ssh -L 8080:127.0.0.1:8080 tu-usuario@tu-vps
```

Con el túnel abierto, `ws://127.0.0.1:8080/ws` en tu máquina llega al
agente del VPS.

## 3. El cliente Tauri

```bash
cd client
cargo tauri dev
```

(vas a necesitar `cargo install tauri-cli` si no lo tenés, y las
dependencias de sistema normales de Tauri para tu SO).

`client/dist/index.html` es un frontend de referencia en vanilla JS,
solo para probar el flujo de punta a punta (conectar → listar
servidores → ver logs). Reemplazalo por el framework que ya usás en tu
launcher — la parte que importa es `src-tauri/src/main.rs`, que expone
estos comandos invocables desde JS:

- `connect_agent(url)`
- `list_servers()`
- `start_server(id)` / `stop_server(id)` / `restart_server(id)`
- `sync_mods(id)` — fuerza una resincronización de packwiz (reinicia el contenedor)
- `subscribe_logs(id)` / `unsubscribe_logs(id)`

Y un evento de Tauri, `server-event`, con el payload tipado como
`ServerEvent` (`servers`, `log_line`, `status_changed`, `ack`, `error`).

## Compartir el agente con gente de confianza

Un solo agente corre en el equipo de los servidores (como servicio) y todos,
incluido el dueño, se conectan a él en modo **remoto**. El modo local del manager
arranca un agente propio solo para ese equipo.

```bash
# En el equipo del agente. --root es el mismo que en `serve`.
lumineria-agent user --root /ruta/minecraft-network add ana   # muestra su clave una sola vez
lumineria-agent user --root /ruta/minecraft-network list
lumineria-agent user --root /ruta/minecraft-network remove ana  # se desconecta en segundos
```

Cada persona abre un túnel SSH (`ssh -L 8080:127.0.0.1:8080 usuario@servidor`) y
conecta el manager a `ws://localhost:8080/ws?token=SU_CLAVE`. Los demás ven un
aviso de quién pidió cada cambio.

Todas las claves tienen **los mismos permisos que el token principal**, incluida
la consola y el borrado: dáselas solo a gente de confianza.

## Copias de seguridad de mundos

Pestaña «Copias» de cada servidor. Se guardan en `<root>/.backups/<id>/` como
`.tar.gz` con el mundo (`level-name`) y sus carpetas `_nether` y `_the_end`.
Crear y restaurar exigen el servidor apagado, y mientras dura la operación no
arranca ningún servidor del agente. Antes de restaurar se guarda el estado
actual. Borrar una copia la mueve a la papelera. No hay copias programadas.

## Convención de nombres

El `id` de cada servidor es el nombre de su carpeta, sanitizado con la
misma regla que ya usa `sanitize_name()` en `lib_podman.sh` (para que
coincida con el nombre real del contenedor que genera
`generate_podman_compose`). No hace falta ningún registro central: la
carpeta con `server.env` adentro ES la fuente de verdad, la agrega o
la quita el agente automáticamente en cada `ListServers`.

## Qué falta (a propósito, para después)

- Autenticación en el WebSocket (aunque vaya por túnel SSH, conviene un
  token compartido en el primer mensaje).
- El programa de drag-and-drop en Rust+Tauri que resuelve mods contra
  packwiz/Modrinth y, si no los encuentra, los manda por el túnel SSH.
  No toca nada de este workspace — es un tercer proyecto que puede
  reusar el crate `protocol` si en algún momento necesita hablar con
  el agente también.
