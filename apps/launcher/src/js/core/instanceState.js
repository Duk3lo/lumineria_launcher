// Única fuente de verdad del estado de cada instancia. Las pestañas no guardan su
// copia: leen de aquí y se repintan al cambiar (`subscribeInstance`).
//
// phase: 'idle' | 'syncing' (comprobando/instalando mods) | 'preparing' (descargas previas
// al lanzamiento, cancelable) | 'running' (el juego está abierto).
import { createStore } from './store.js';
import { listen, invoke } from './tauri.js';

const IDLE = Object.freeze({ phase: 'idle', percent: 0, label: '' });
export const instancesStore = createStore(new Map());

export const getInstanceState = (id) => instancesStore.get().get(id) || IDLE;
export const isRunning = (id) => getInstanceState(id).phase === 'running';
export const isSyncing = (id) => getInstanceState(id).phase === 'syncing';
export const isPreparing = (id) => getInstanceState(id).phase === 'preparing';
/** Ocupada: no se puede lanzar otra acción encima (sincronizando o preparando). */
export const isBusy = (id) => ['syncing', 'preparing'].includes(getInstanceState(id).phase);

/** Cambia la fase (y opcionalmente progreso/etiqueta). Solo notifica si algo cambió. */
export function setInstanceState(id, patch) {
    const prev = getInstanceState(id);
    const next = { ...prev, ...patch };
    if (next.phase === prev.phase && next.percent === prev.percent && next.label === prev.label) return;
    instancesStore.update((map) => {
        const copy = new Map(map);
        if (next.phase === 'idle' && !next.percent && !next.label) copy.delete(id);
        else copy.set(id, Object.freeze(next));
        return copy;
    });
}

/** Progreso de una tarea larga de la instancia (0 lo oculta). */
export const setProgress = (id, percent, label = '') => setInstanceState(id, { percent: Math.max(0, Math.min(percent, 100)), label });

export const setPhase = (id, phase) => setInstanceState(id, phase === 'idle' ? { phase, percent: 0, label: '' } : { phase });

/** Avisa a `fn(id, state)` solo cuando cambia el estado de esa instancia. */
export function subscribeInstance(fn) {
    let before = instancesStore.get();
    return instancesStore.subscribe((now) => {
        for (const [id, st] of now) if (before.get(id) !== st) fn(id, st);
        for (const id of before.keys()) if (!now.has(id)) fn(id, IDLE);
        before = now;
    });
}

const playStarts = new Map();
export function playedMinutes(id) {
    return Math.floor((Number(localStorage.getItem('lum.playtime.' + id)) || 0) / 60000);
}
export function recordSession(id, start, end) {
    const key = 'lum.playtime.' + id;
    if (end > start) localStorage.setItem(key, String((Number(localStorage.getItem(key)) || 0) + end - start));
}
let started = false;
/** El backend (Rust) manda sobre «jugando»: se enlaza una sola vez. */
export function initInstanceState() {
    if (started) return;
    started = true;
    listen('game-started', ({payload:{id}}) => {
        playStarts.set(id, Date.now());
        setPhase(id, 'running');
    });
    listen('game-stopped', ({payload:{id}}) => {
        setPhase(id, 'idle');
        const start = playStarts.get(id);
        playStarts.delete(id);
        if (start === undefined) return;
        try {
            recordSession(id,start,Date.now());
            const badge = document.getElementById('played-' + id);
            if (badge) badge.textContent = playedMinutes(id) + ' min';
        } catch { console.warn('No se pudo guardar el tiempo de juego.'); }
    });
    // Si el launcher se recargó con el juego abierto, el backend es quien sabe la verdad.
    invoke('running_instance_ids')
        .then((ids) => ids.forEach((id) => { if (getInstanceState(id).phase === 'idle') setPhase(id, 'running'); }))
        .catch((e) => console.warn('No se pudo consultar las instancias en marcha:', e));
}
