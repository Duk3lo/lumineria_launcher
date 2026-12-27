// Bus de eventos mínimo para desacoplar módulos de la interfaz (p. ej. la
// lista de servidores no necesita importar el detalle del servidor).
const bus = new EventTarget();

export const EVENTS = {
    PACK_MODS: 'pack:mods',
    AGENT_ERROR: 'agent:error',
    OPEN_STUDIO: 'studio:open',
    OPEN_SERVER: 'server:open',
    // El agente dejó de responder a una petición (ver core/tauri.js).
    CONNECTION_LOST: 'connection:lost',
};

export function emit(name, detail) {
    bus.dispatchEvent(new CustomEvent(name, { detail }));
}

export function on(name, handler) {
    const listener = e => handler(e.detail);
    bus.addEventListener(name, listener);
    return () => bus.removeEventListener(name, listener);
}
