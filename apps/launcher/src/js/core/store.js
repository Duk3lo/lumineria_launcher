// Store mínimo sin dependencias: get / set / update / subscribe.
// `set` solo notifica si el valor cambia (Object.is); para objetos hay que
// pasar una referencia nueva (update lo facilita).
export function createStore(initial) {
    let value = initial;
    const listeners = new Set();

    return {
        get: () => value,
        set(next) {
            if (Object.is(next, value)) return value;
            value = next;
            for (const fn of [...listeners]) {
                try { fn(value); } catch (e) { console.error('Error en suscriptor del store:', e); }
            }
            return value;
        },
        update(fn) {
            return this.set(fn(value));
        },
        subscribe(fn) {
            listeners.add(fn);
            return () => listeners.delete(fn);
        },
    };
}
