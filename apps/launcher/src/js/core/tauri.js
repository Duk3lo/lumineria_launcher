function tauri() {
    if (!window.__TAURI__) {
        throw new Error('window.__TAURI__ todavía no está listo (¿se llamó antes de DOMContentLoaded?)');
    }
    return window.__TAURI__;
}

// Los comandos con error tipado rechazan con { kind, message }; los demás con
// una cadena. Se normalizan a un Error con `kind` cuyo toString() es el mensaje,
// así `${e}`, `e.message` y String(e) siguen funcionando igual que con cadenas.
export class LauncherError extends Error {
    constructor(kind, message) {
        super(message);
        this.name = 'LauncherError';
        this.kind = kind;
    }
    toString() {
        return this.message;
    }
}

export function normalizeError(e) {
    if (e && typeof e === 'object' && typeof e.kind === 'string' && typeof e.message === 'string') {
        return new LauncherError(e.kind, e.message);
    }
    return e;
}

export async function invoke(cmd, args) {
    try {
        return await tauri().core.invoke(cmd, args);
    } catch (e) {
        throw normalizeError(e);
    }
}

export function listen(event, handler) {
    return tauri().event.listen(event, handler);
}

/** Abre una URL en el navegador del sistema (plugin shell). */
export async function openExternal(url) {
    await tauri().shell.open(url);
}

export const updater = new Proxy({}, {
    get: (_target, prop) => tauri().updater?.[prop]
});

export const tauriProcess = new Proxy({}, {
    get: (_target, prop) => tauri().process?.[prop]
});