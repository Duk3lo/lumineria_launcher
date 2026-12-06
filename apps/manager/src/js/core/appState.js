// Estado compartido del manager en stores pequeños: una sola fuente de verdad.
// Quien cambia el estado llama a `set`; las vistas se suscriben y se repintan.
// Nada de eventos DOM sueltos ni copias del mismo dato en cada módulo.
import { createStore } from './store.js';

/** Servidores que reporta el agente (llega entero en cada evento `servers`). */
export const serversStore = createStore([]);
/** Runtimes del agente al conectar (p. ej. ["podman"]). */
export const runtimesStore = createStore([]);
/** Hay una operación larga (instalar, actualizar…) que modifica el servidor. */
export const busyStore = createStore(false);

/** Servidor abierto en la vista de detalle. */
export const currentServerStore = createStore({ id: null, type: null, mcVersion: null, icon: null });
/** Vista de solo lectura del servidor abierto: `current.id` siempre refleja el store. */
export const current = {
    get id() { return currentServerStore.get().id; },
    get type() { return currentServerStore.get().type; },
    get mcVersion() { return currentServerStore.get().mcVersion; },
    get icon() { return currentServerStore.get().icon; },
};
export const setCurrentServer = (patch) => currentServerStore.update((c) => ({ ...c, ...patch }));
export const clearCurrentServer = () => currentServerStore.set({ id: null, type: null, mcVersion: null, icon: null });

const BUSY_TIMEOUT_MS = 10 * 60 * 1000;
let busyTimer = null;

export function setOperationBusy(value) {
    const busy = Boolean(value);
    clearTimeout(busyTimer);
    // Por si nunca llega el aviso de fin, no se deja la interfaz bloqueada para siempre.
    if (busy) busyTimer = setTimeout(() => busyStore.set(false), BUSY_TIMEOUT_MS);
    busyStore.set(busy);
}

/** Sin agente no hay servidores, ni runtimes, ni operación en curso. */
export function resetAppState() {
    setOperationBusy(false);
    serversStore.set([]);
    runtimesStore.set([]);
    clearCurrentServer();
}
