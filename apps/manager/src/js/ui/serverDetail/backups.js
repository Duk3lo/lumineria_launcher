// Pestaña "Copias": copias de seguridad de los mundos del servidor abierto.
import { listBackups, createBackup, restoreBackup, deleteBackup } from '../../features/actions.js';
import { h } from '../../utils/dom.js';
import { showConfirm } from '../confirmModal.js';
import { toastError, toastWarning } from '../toast.js';
import { withGuard } from '../guard.js';
import { STATE } from '../../core/state.js';

const current = STATE.current;
const NAME_PATTERN = /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/;

let serverStatus = null;

function el(id) {
    return document.getElementById(id);
}

function defaultName() {
    const now = new Date();
    const pad = (n) => String(n).padStart(2, '0');
    return `mundo-${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`
        + `-${pad(now.getHours())}${pad(now.getMinutes())}${pad(now.getSeconds())}`;
}

function formatSize(bytes) {
    const units = ['B', 'KB', 'MB', 'GB', 'TB'];
    const exp = Math.min(units.length - 1, Math.floor(Math.log(Math.max(bytes, 1)) / Math.log(1024)));
    return `${(bytes / 1024 ** exp).toFixed(exp ? 1 : 0)} ${units[exp]}`;
}

// Crear y restaurar solo con el servidor apagado (el agente también lo exige).
function applyAvailability() {
    const proxy = current.type === 'velocity';
    const stopped = serverStatus === 'stopped' || serverStatus === 'missing';
    el('backups-hint').textContent = proxy
        ? 'Velocity es un proxy: no tiene mundo que copiar.'
        : stopped
            ? 'Incluye el mundo, el Nether y el End.'
            : 'Apaga el servidor para crear o restaurar copias.';
    el('btn-backup-create').disabled = proxy || !stopped;
    el('backups-list').querySelectorAll('[data-needs-stopped]').forEach(button => {
        button.disabled = proxy || !stopped;
    });
}

export function setBackupsServerStatus(status) {
    serverStatus = status;
    applyAvailability();
}

export function showBackupsFor(server) {
    serverStatus = server.status;
    el('backups-list').replaceChildren();
    el('backup-name-input').value = '';
    applyAvailability();
}

export function refreshBackups() {
    if (!current.id) return;
    listBackups(current.id).catch(e => toastError(e, 'No se pudieron leer las copias'));
}

function renderRow(backup) {
    const restore = h('button', { type: 'button', className: 'secondary-btn', dataset: { needsStopped: '' } },
        'Restaurar');
    restore.onclick = async () => {
        const id = current.id;
        const ok = await showConfirm(
            `El mundo actual se sustituirá por la copia '${backup.name}'.\nAntes se guarda automáticamente una copia del estado actual.`,
            'Restaurar copia del mundo',
            { danger: true, confirmLabel: 'Sí, restaurar' },
        );
        if (ok) restoreBackup(id, backup.name).catch(e => toastError(e, 'No se pudo restaurar'));
    };

    const remove = h('button', { type: 'button', className: 'secondary-btn backups-delete' }, 'Borrar');
    remove.onclick = async () => {
        const id = current.id;
        const ok = await showConfirm(
            `La copia '${backup.name}' se moverá a la papelera, donde se conserva 30 días.`,
            'Borrar copia',
            { danger: true, confirmLabel: 'Mover a la papelera' },
        );
        if (ok) deleteBackup(id, backup.name).catch(e => toastError(e, 'No se pudo borrar'));
    };

    const date = new Date(backup.created_at).toLocaleString();
    return h('li', { className: 'backups-row' },
        h('div', { className: 'backups-info' },
            h('strong', {}, backup.name),
            h('span', {}, `${date} · ${formatSize(backup.size_bytes)}`),
        ),
        restore, remove,
    );
}

export function renderBackups({ id, backups }) {
    if (id !== current.id) return;
    const rows = backups.length
        ? backups.map(renderRow)
        : [h('li', { className: 'backups-empty' }, 'Todavía no hay copias.')];
    el('backups-list').replaceChildren(...rows);
    applyAvailability();
}

export function initBackupsTab() {
    el('tab-btn-backups').addEventListener('click', refreshBackups);
    el('btn-backups-refresh').onclick = refreshBackups;
    withGuard(el('btn-backup-create'), async () => {
        const input = el('backup-name-input');
        const name = input.value.trim() || defaultName();
        if (!NAME_PATTERN.test(name)) {
            toastWarning('Usa hasta 64 letras, números, "-", "_" o ".", empezando por letra o número.');
            return;
        }
        await createBackup(current.id, name);
        input.value = '';
    });
}
