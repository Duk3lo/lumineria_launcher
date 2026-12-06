import { h } from '../utils/dom.js';
import { icon } from '../core/icons.js';

const MAX_TOASTS = 4;

// Traduce errores técnicos a mensajes comprensibles. El detalle original se conserva aparte.
const FRIENDLY = [
    [/connection refused|os error 111|no se pudo conectar|failed to connect|tcp connect/i,
        'No se pudo conectar con el agente. Comprueba que esté encendido y que la dirección sea correcta.'],
    [/timed out|timeout|deadline/i, 'La operación tardó demasiado en responder. Inténtalo de nuevo.'],
    [/401|403|unauthori[sz]ed|forbidden|invalid token|token/i, 'El agente rechazó la conexión. Revisa el token o las credenciales.'],
    [/not connected|no conectado|no hay conexi|sin conexi|broken pipe|connection (reset|closed)/i,
        'No hay conexión con el agente. Vuelve a conectarte e inténtalo otra vez.'],
    [/address already in use|puerto.*(uso|ocupado)|port.*in use/i, 'Ese puerto ya está en uso. Elige otro.'],
    [/already exists|ya existe/i, 'Ya existe algo con ese nombre.'],
    [/permission denied|acceso denegado|access is denied/i, 'No hay permisos suficientes para hacer esto.'],
    [/not found|no existe|no encontrad/i, 'No se encontró lo que se pedía. Puede que ya no exista.'],
    [/no space left|disk full/i, 'No queda espacio en disco.'],
];

// Mensajes por `kind` para los errores tipados del backend ({ kind, message }).
// Los kinds que no están aquí usan el propio `message` del backend.
const KIND_MESSAGES = {
    not_connected: 'No hay conexión con el agente. Vuelve a conectarte e inténtalo otra vez.',
    send_failed: 'No hay conexión con el agente. Vuelve a conectarte e inténtalo otra vez.',
    connect_failed: 'No se pudo conectar con el agente. Comprueba que esté encendido y que la dirección sea correcta.',
    io: 'No se pudo leer o guardar un archivo local.',
};

function hasKind(e) {
    return e !== null && typeof e === 'object' && typeof e.kind === 'string' && typeof e.message === 'string';
}

export function errorDetails(e) {
    if (e instanceof Error) return e.message;
    if (typeof e === 'string') return e;
    if (hasKind(e)) return e.message;
    try { return JSON.stringify(e); } catch { return String(e); }
}

export function friendlyError(e) {
    if (hasKind(e)) {
        if (KIND_MESSAGES[e.kind]) return KIND_MESSAGES[e.kind];
        if (e.kind === 'incompatible_agent' || e.kind === 'invalid_input') return e.message;
    }
    const raw = errorDetails(e);
    for (const [re, msg] of FRIENDLY) if (re.test(raw)) return msg;
    return 'Algo salió mal.';
}

function container() {
    return document.getElementById('toast-container');
}

// action: { label, onClick } -> botón en el aviso (p. ej. "Deshacer"); se cierra al pulsarlo.
export function toast(message, kind = 'info', { details = null, duration = null, action = null } = {}) {
    const box = container();
    if (!box) return null;
    while (box.children.length >= MAX_TOASTS) box.firstElementChild.remove();

    let timer = null;
    const close = () => { clearTimeout(timer); node.remove(); };

    // info no tiene icono en el sprite: se muestra el glifo de texto ℹ.
    const iconName = { success: 'check', error: 'x', warning: 'triangle-alert' }[kind];
    const body = h('div', { className: 'toast-body' }, h('div', { className: 'toast-text' }, message));

    if (details && details !== message) {
        const pre = h('pre', { className: 'toast-details hidden' }, details);
        const toggle = h('button', { type: 'button', className: 'toast-link' }, 'Ver detalles');
        toggle.onclick = () => {
            const hidden = pre.classList.toggle('hidden');
            toggle.textContent = hidden ? 'Ver detalles' : 'Ocultar detalles';
        };
        body.append(toggle, pre);
    }

    if (action) {
        const actionBtn = h('button', { type: 'button', className: 'toast-link toast-action' }, action.label);
        actionBtn.onclick = () => { close(); action.onClick(); };
        body.append(actionBtn);
    }

    const closeBtn = h('button', { type: 'button', className: 'toast-close', title: 'Cerrar', 'aria-label': 'Cerrar aviso' }, icon('x'));
    closeBtn.onclick = close;

    const node = h('div', { className: `toast toast-${kind}`, role: kind === 'error' ? 'alert' : 'status' },
        h('span', { className: 'toast-icon', 'aria-hidden': 'true' }, iconName ? icon(iconName) : 'ℹ'), body, closeBtn);
    box.append(node);

    const ms = duration ?? (kind === 'error' ? 12000 : 4000);
    if (ms > 0) timer = setTimeout(close, ms);
    return node;
}

export const toastSuccess = (m) => toast(m, 'success');
export const toastWarning = (m) => toast(m, 'warning');

// Muestra un error comprensible; contexto = qué se intentaba hacer ("No se pudo arrancar el servidor").
export function toastError(e, context = null) {
    const friendly = friendlyError(e);
    const message = context ? `${context}. ${friendly}` : friendly;
    console.error(context || 'Error', e);
    return toast(message, 'error', { details: errorDetails(e) });
}
