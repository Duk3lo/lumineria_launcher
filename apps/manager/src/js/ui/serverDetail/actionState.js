import { busyStore } from '../../core/appState.js';

// Deshabilita los botones que pueden causar problemas mientras no tienen sentido:
// según el estado del servidor (p. ej. Detener con el contenedor parado) y mientras
// hay una instalación o actualización en curso.

// Botones de la cabecera y en qué estados del servidor se pueden usar.
const POWER_RULES = {
    'btn-detail-start': ['stopped'],
    'btn-detail-stop': ['running', 'unknown'],
    'btn-detail-kill': ['running', 'restarting', 'unknown'],
    'btn-detail-restart': ['running'],
};

// Botones que no deben pulsarse mientras otra operación larga modifica el servidor.
const BUSY_LOCKED = [
    'btn-detail-start', 'btn-detail-restart',
    'btn-pw-sync-server', 'btn-pw-verify-deps', 'btn-pw-add', 'btn-pw-upload-custom', 'btn-pw-remove',
    'btn-pw-publish', 'btn-pw-unpublish',
    'btn-update-engine', 'btn-repair-engine', 'btn-update-mods',
    'btn-update-velocity-plugins', 'btn-update-all', 'btn-backup-create',
];

const MISSING_HINT = 'Falta el contenedor del servidor: repáralo en Actualizaciones, «Reparar».';
const BUSY_HINT = 'Hay una operación en curso; espera a que termine.';

let status = 'unknown';

function setDisabled(id, disabled, hint) {
    const btn = document.getElementById(id);
    if (!btn) return;
    btn.disabled = disabled;
    if (disabled && hint) btn.title = hint;
    else btn.removeAttribute('title');
}

export function applyActionState() {
    const busy = busyStore.get();
    for (const [id, allowed] of Object.entries(POWER_RULES)) {
        const byStatus = allowed.includes(status);
        const hint = status === 'missing' ? MISSING_HINT : null;
        setDisabled(id, !byStatus || (busy && BUSY_LOCKED.includes(id)), hint || (busy ? BUSY_HINT : null));
    }
    for (const id of BUSY_LOCKED) {
        if (id in POWER_RULES) continue;
        setDisabled(id, busy, busy ? BUSY_HINT : null);
    }
    // Botones «Añadir al pack» del panel Descubrir: su estado (data-state) lo marca discover.js.
    for (const btn of document.querySelectorAll('.pw-discover-add')) {
        btn.disabled = busy || btn.dataset.state !== 'idle';
        if (busy) btn.title = BUSY_HINT;
        else btn.removeAttribute('title');
    }
    // Con el contenedor perdido el mismo servidor no se puede sincronizar.
    if (status === 'missing') setDisabled('btn-pw-sync-server', true, MISSING_HINT);
}

export function setServerStatus(next) {
    status = next || 'unknown';
    applyActionState();
}

export function initActionState() {
    // El bloqueo sigue al estado de «operación en curso»; withGuard llama a applyActionState al terminar.
    busyStore.subscribe(applyActionState);
}
