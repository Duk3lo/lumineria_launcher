# Comandos del monorepo Lumineria. Uso: `just <receta>` (instalar: cargo install just)

# Lista las recetas
default:
    @just --list

# Compila el agente y lo copia como sidecar del manager
sidecar:
    cargo build -p agent --release
    cp "$(cargo metadata -q --format-version 1 | python3 -c 'import sys,json;print(json.load(sys.stdin)["target_directory"])')/release/lumineria-agent" "apps/manager/src-tauri/lumineria-agent-$(rustc -vV | sed -n 's/host: //p')"

# Abre el launcher en modo desarrollo
launcher:
    cd apps/launcher && cargo tauri dev

# Abre el manager en modo desarrollo (compila el sidecar antes)
manager: sidecar
    cd apps/manager && cargo tauri dev

# Comprobación completa: clippy estricto + tests + JS + auditoría
check: sidecar
    # El manager solo: en el workspace entero otros paquetes le activan features que le faltan.
    cargo check -p client --no-default-features
    cargo clippy --workspace --all-targets --all-features -- -D warnings
    cargo nextest run --workspace || cargo test --workspace
    find apps -path '*/src/js/*.js' -exec node --check {} \;
    node --test apps/launcher/tests/ apps/manager/tests/
    cargo audit

# Busca código copiado y pegado en Rust y JS
duplicados:
    npx --yes jscpd apps crates --ignore "**/target/**,**/gen/**,**/launcher-preview/**" --min-lines 8

# Genera el instalador del launcher
build-launcher:
    cd apps/launcher && cargo tauri build

# Genera el instalador del manager (sin firmar para el actualizador: eso lo hace GitHub)
build-manager:
    cd apps/manager && cargo tauri build --config '{"bundle":{"createUpdaterArtifacts":false}}'
