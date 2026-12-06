import { updateStatus } from './status.js';
import { STATE } from '../core/state.js';
import { resetAppState } from '../core/appState.js';
import { dismissDialog } from './confirmModal.js';
import { forgetLogs } from '../features/logs.js';

// Estados de la conexión con el agente. Se reflejan en la barra lateral y en el
// panel `#conn-state` de la vista de conexión.
export const CONN = Object.freeze({
    IDLE: 'idle',
    CONNECTING: 'connecting',
    CONNECTED: 'connected',
    RECONNECTING: 'reconnecting',
    ERROR: 'error',
});

const LOOK = {
    idle: { label: 'Desconectado', color: '#f38ba8' },
    connecting: { label: 'Conectando...', color: '#f9e2af' },
    connected: { label: 'Conectado', color: '#a6e3a1' },
    reconnecting: { label: 'Reconectando...', color: '#f9e2af' },
    error: { label: 'Sin conexión', color: '#f38ba8' },
};

const MODE_TEXT = {
    local: 'Modo local: el agente corre en este equipo y gestiona la carpeta que elegiste.',
    remote: 'Modo remoto: el agente corre en otro equipo (por ejemplo, un VPS).',
};

let current = CONN.IDLE;

export function currentConnection() {
    return current;
}

// Pinta el estado. `detail` sustituye la explicación por un motivo concreto (p. ej. un error).
// `canRetry` muestra el botón "Reconectar".
export function setConnection(state, { detail = null, canRetry = false } = {}) {
    const wasOnline = current === CONN.CONNECTED;
    current = state;
    applyGate(state === CONN.CONNECTED, wasOnline);
    const look = LOOK[state] ?? LOOK.idle;
    const modeLabel = STATE.mode === 'local' ? 'local' : STATE.mode === 'remote' ? 'remoto' : '';
    const label = state === CONN.CONNECTED && modeLabel ? `${look.label} (${modeLabel})` : look.label;
    updateStatus(label, look.color);

    const box = document.getElementById('conn-state');
    if (box) box.dataset.state = state;
    const labelEl = document.getElementById('conn-state-label');
    if (labelEl) labelEl.textContent = label;
    const hintEl = document.getElementById('conn-state-hint');
    if (hintEl) hintEl.textContent = detail ?? MODE_TEXT[STATE.mode] ?? 'Elige un modo y conéctate a tu agente.';
    const btn = document.getElementById('btn-reconnect');
    if (btn) btn.classList.toggle('hidden', !canRetry);
}

// Punto único que decide qué se ve según la conexión con el agente.
// Sin conexión (desconectado, conectando, reconectando, error) solo queda la
// pantalla de conexión: las vistas y elementos marcados con data-needs-connection
// se ocultan (CSS con body[data-conn]) y ningún modal o detalle sobrevive.
// Al caer una conexión establecida se cierran diálogos, paneles y logs abiertos.
function applyGate(online, wasOnline) {
    document.body.dataset.conn = online ? 'online' : 'offline';
    const viewConn = document.getElementById('view-connection');

    if (online) {
        viewConn?.classList.add('hidden');
        return;
    }

    viewConn?.classList.remove('hidden');
    document.querySelectorAll('.view-section[data-needs-connection]')
        .forEach(view => view.classList.add('hidden'));
    // Una instalación en curso no sigue viva sin el agente.
    document.getElementById('progress-wrap')?.classList.add('hidden');

    if (!wasOnline) return;
    // Se cancela lo pendiente (p. ej. una confirmación) y se cierra cualquier modal.
    dismissDialog();
    document.querySelectorAll('.modal').forEach(modal => modal.classList.add('hidden'));
    forgetLogs();
    resetAppState();
}
