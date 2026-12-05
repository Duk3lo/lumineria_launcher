export const STATE = {
    selectedFolder: null,
    mode: null,
    autoOpenLast: false,
    mojangVersionsCache: [],
    cachedNeoForge: [],
    cachedForge: {},
    cachedProjectVersions: {},
    // Runtimes que reporta el agente al conectar (p. ej. ["podman"]).
    runtimes: [],
    // Servidor abierto en la vista de detalle.
    current: { id: null, type: null, mcVersion: null },
};