// Bus de eventos mínimo para desacoplar módulos de la interfaz (p. ej. la
// lista de servidores no necesita importar el detalle del servidor).
const bus = new EventTarget();

export const EVENTS = {
    OPEN_SERVER: 'server:open',
    // El agente dejó de responder a una petición (ver core/tauri.js).
    CONNECTION_LOST: 'connection:lost',
};

export function emit(name, detail) {
    bus.dispatchEvent(new CustomEvent(name, { detail }));
}

export function on(name, handler) {
    bus.addEventListener(name, (e) => handler(e.detail));
}
