import { h } from '../utils/dom.js';
import { showConfirm } from './confirmModal.js';
import { toast, toastError } from './toast.js';
import { withGuard } from './guard.js';
import { listTrash, restoreTrash, emptyTrash, deleteTrashItem } from '../features/actions.js';

const KIND_LABEL = {
    file: '📄 Archivo', folder: '📁 Carpeta', mod: '🧩 Mod', plugin: '🔌 Plugin', server: '🖥 Servidor',
};
const VIEWS = ['view-connection', 'view-grid', 'view-server-detail'];

let previousNav = null;

function el(id) {
    return document.getElementById(id);
}

function formatDate(iso) {
    const date = new Date(iso);
    return Number.isNaN(date.getTime()) ? iso : date.toLocaleString();
}

export function openTrashView() {
    const nav = document.querySelector('.game-list li.active');
    if (nav && nav.id !== 'btn-nav-trash') previousNav = nav;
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
                `${KIND_LABEL[item.kind] || item.kind} · ${formatDate(item.deleted_at)}`),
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
