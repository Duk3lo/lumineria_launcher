import { emit, EVENTS } from './events.js';

// Errores del backend que significan que se perdió la conexión con el agente.
const LOST_KINDS = ['not_connected', 'send_failed'];

export async function invoke(cmd, args) {
    if (!window.__TAURI__) {
        throw new Error("window.__TAURI__ no está listo todavía.");
    }
    try {
        return await window.__TAURI__.core.invoke(cmd, args);
    } catch (e) {
        if (LOST_KINDS.includes(e?.kind)) emit(EVENTS.CONNECTION_LOST);
        throw e;
    }
}

export function listen(event, handler) {
    if (!window.__TAURI__) {
        throw new Error("window.__TAURI__ no está listo todavía.");
    }
    return window.__TAURI__.event.listen(event, handler);
}