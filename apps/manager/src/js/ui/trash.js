import { h } from '../utils/dom.js';
import { STATE } from '../core/state.js';
import { iconText } from '../core/icons.js';
import { showConfirm } from './confirmModal.js';
import { toast, toastError } from './toast.js';
import { withGuard } from './guard.js';
import { listTrash, restoreTrash, emptyTrash, deleteTrashItem } from '../features/actions.js';

const KIND_LABEL = {
    file: { icon: 'file', label: 'Archivo' },
    folder: { icon: 'folder', label: 'Carpeta' },
    mod: { icon: 'puzzle', label: 'Mod' },
    plugin: { icon: 'puzzle', label: 'Plugin' },
    server: { icon: 'server', label: 'Servidor' },
};
const VIEWS = ['view-connection', 'view-grid', 'view-server-detail', 'view-publish-settings'];

let previousNav = null;

function el(id) {
    return document.getElementById(id);
}

function formatDate(iso) {
    const date = new Date(iso);
    return Number.isNaN(date.getTime()) ? iso : date.toLocaleString();
}

// Entrada de modo (local/remoto) a la que volver al cerrar la papelera.
function modeNav() {
    return document.getElementById(STATE.mode === 'remote' ? 'btn-nav-remote' : 'btn-nav-local');
}

export function openTrashView() {
    const nav = document.querySelector('#btn-nav-local.active, #btn-nav-remote.active');
    previousNav = nav ?? modeNav();
    document.querySelectorAll('.game-list li').forEach(li => li.classList.remove('active'));
    el('btn-nav-trash').classList.add('active');
    VIEWS.forEach(id => el(id).classList.add('hidden'));
    el('view-trash').classList.remove('hidden');
    refreshTrash();
}

function closeTrashView() {
    el('view-trash').classList.add('hidden');
    el('btn-nav-trash').classList.remove('active');
    previousNav?.classList.add('active');
    el('view-grid').classList.remove('hidden');
}

async function refreshTrash() {
    try {
        await listTrash();
    } catch (e) {
        toastError(e, 'No se pudo leer la papelera');
    }
}

// Texto del toast de "Movido a la papelera" con botón Deshacer.
export function handleTrashedEvent(item) {
    toast(`Movido a la papelera: ${item.original_path}`, 'success', {
        duration: 10000,
        action: {
            label: 'Deshacer',
            onClick: () => restoreTrash(item.id).catch(e => toastError(e, 'No se pudo restaurar')),
        },
    });
    if (!el('view-trash').classList.contains('hidden')) refreshTrash();
}

export function handleTrashRestoredEvent() {
    if (!el('view-trash').classList.contains('hidden')) refreshTrash();
}

function renderRow(item) {
    const restore = h('button', { type: 'button', className: 'secondary-btn' }, 'Restaurar');
    restore.onclick = () => restoreTrash(item.id).catch(e => toastError(e, 'No se pudo restaurar'));

    const remove = h('button', {
        type: 'button', className: 'secondary-btn', style: 'color:#f38ba8; border-color:#f38ba8;',
    }, 'Eliminar definitivamente');
    remove.onclick = async () => {
        const ok = await showConfirm(
            `¿Eliminar '${item.original_path}' definitivamente?\nNo se podrá recuperar.`,
            'Eliminar definitivamente',
            { danger: true },
        );
        if (!ok) return;
        deleteTrashItem(item.id).catch(e => toastError(e, 'No se pudo eliminar'));
    };

    return h('div', { style: 'display:flex; align-items:center; gap:12px; padding:10px; border-bottom:1px solid #313244;' },
        h('div', { style: 'flex:1; min-width:0;' },
            h('div', { style: 'font-family:monospace; color:#cdd6f4; overflow-wrap:anywhere;' }, item.original_path),
            h('div', { style: 'font-size:0.8em; color:#6c7086;' },
                KIND_LABEL[item.kind]
                    ? iconText(KIND_LABEL[item.kind].icon, `${KIND_LABEL[item.kind].label} · ${formatDate(item.deleted_at)}`)
                    : `${item.kind} · ${formatDate(item.deleted_at)}`),
        ),
        restore, remove,
    );
}

export function renderTrash(items) {
    const list = el('trash-list');
    if (items.length === 0) {
        list.replaceChildren(h('p', { style: 'color:#6c7086;' }, 'La papelera está vacía.'));
    } else {
        list.replaceChildren(...items.map(renderRow));
    }
    el('btn-trash-empty').disabled = items.length === 0;
}

export function initTrash() {
    el('btn-nav-trash').onclick = openTrashView;
    el('btn-trash-back').onclick = closeTrashView;
    el('btn-trash-refresh').onclick = refreshTrash;
    withGuard(el('btn-trash-empty'), async () => {
        const ok = await showConfirm(
            'Se eliminarán definitivamente todos los elementos de la papelera. No se podrán recuperar.',
            'Vaciar la papelera',
            { danger: true, confirmLabel: 'Sí, vaciar' },
        );
        if (ok) await emptyTrash();
    });
}
