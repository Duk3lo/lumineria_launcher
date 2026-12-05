# Lumineria (monorepo)

Launcher de Minecraft para jugadores + manager de servidores para el mini estudio. Rust + Tauri 2, frontend en JS vanilla sin bundler.

## Estructura
- `apps/launcher/` — launcher de jugadores (`src-tauri/` Rust, `src/` JS). Lee `https://lumineria.duckdns.org/modpacks.json`.
- `apps/manager/` — app de administración; lanza `crates/agent` como sidecar (`lumineria-agent-<triple>`).
- `crates/agent/` — servicio que gestiona servidores (podman), packwiz, publicación local (HTTPS con rustls-acme) o por SSH/rsync.
- `crates/protocol/` — mensajes WebSocket manager ↔ agent.
- `crates/common/` (`lumineria-common`) — código compartido: regla de Java, versiones Forge/NeoForge, structs packwiz. Antes de duplicar lógica entre apps, ponla aquí.

## Comandos (`just`)
- `just launcher` / `just manager` — modo desarrollo (manager compila el sidecar antes).
- `just sidecar` — necesario si `cargo check -p client` falla por `lumineria-agent-*`.
- `just check` — clippy estricto + tests + `node --check` + `cargo audit`. Debe quedar en verde antes de commitear.
- `just duplicados` — detecta copia-pega (jscpd).

## Reglas
- Todo lo hacen los programas en Rust: nada de scripts bash ni herramientas externas nuevas.
- Dependencias compartidas en `[workspace.dependencies]` del `Cargo.toml` raíz.
- Seguridad: validar ids/rutas que vengan del frontend o de la red (`pathguard.rs` en el launcher, `validation.rs` en el agent); nada de `innerHTML` con datos dinámicos (usar los helpers DOM); respetar la CSP.
- No subir `.env`, claves ni el sidecar compilado.
- Commits: Conventional Commits en español. Sin push sin confirmación del dueño.
- Un hook ejecuta `cargo fmt` en todo el workspace: no mezclar reformateos ajenos en los commits.
- El auto-update del launcher depende de los releases de este repo (`Duk3lo/lumineria_launcher`): no renombrarlo.
