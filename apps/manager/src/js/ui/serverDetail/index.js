import {
    sendAction, confirmDelete, openServerFolder, listVelocityPlugins, listPackwizMods,
} from '../../features/actions.js';
import { openLogs, closeLogs } from '../../features/logs.js';
import { withGuard } from '../guard.js';
import { STATE } from '../../core/state.js';
import { EVENTS, on } from '../../core/events.js';
import { initFilesTab, showFilesFor } from './files.js';
import { initPluginsTab } from './plugins.js';
import { initSettingsTab } from './settings.js';
import { initLogsTab } from './logs.js';
import { initUpdatesTab } from './updates.js';
import { initModsTab } from './mods.js';
import { initBackupsTab, showBackupsFor, setBackupsServerStatus } from './backups.js';

export { handleFilesListEvent, handleFileContentEvent, refreshExplorers } from './files.js';
export { handleVelocityPluginsListEvent } from './plugins.js';
export { appendPackwizLog, appendUpdateLog } from './logs.js';
export { renderPackwizMods } from './mods.js';
export { renderBackups, refreshBackups } from './backups.js';

const current = STATE.current;

const viewGrid = document.getElementById('view-grid');
const viewDetail = document.getElementById('view-server-detail');

// Elementos del DOM
const titleEl = document.getElementById('detail-title');
const badgeEl = document.getElementById('detail-badge');
const statusTextEl = document.getElementById('detail-status-text');

// Vuelve a la lista de servidores.
function showGrid() {
    current.id = null;
    viewDetail.classList.add('hidden');
    viewGrid.classList.remove('hidden');
}

// Cabecera de la vista de detalle: volver, pestañas y acciones básicas.
function initHeader() {
    // Botón Volver
    const btnBack = document.getElementById('btn-back-grid');
    if (btnBack) {
        btnBack.addEventListener('click', async () => {
            await closeLogs();
            showGrid();
        });
    }

    // Pestañas
    const tabBtns = document.querySelectorAll('.tab-btn[data-tab]');
    const tabPanes = document.querySelectorAll('.tab-pane');

    tabBtns.forEach(btn => {
        btn.addEventListener('click', () => {
            tabBtns.forEach(b => b.classList.remove('active'));
            tabPanes.forEach(p => p.classList.add('hidden'));

            btn.classList.add('active');
            const targetPane = document.getElementById(btn.dataset.tab);
            if (targetPane) targetPane.classList.remove('hidden');
        });
    });

    const btnStart = document.getElementById('btn-detail-start');
    if (btnStart) {
        withGuard(btnStart, async () => {
            if (await sendAction('start_server', current.id)) setTimeout(() => openLogs(current.id), 1500);
        });
    }

    const btnStop = document.getElementById('btn-detail-stop');
    if (btnStop) withGuard(btnStop, () => sendAction('stop_server', current.id));

    const btnRestart = document.getElementById('btn-detail-restart');
    if (btnRestart) {
        withGuard(btnRestart, async () => {
            if (await sendAction('restart_server', current.id)) setTimeout(() => openLogs(current.id), 1500);
        });
    }

    const btnDelete = document.getElementById('btn-detail-delete');
    if (btnDelete) {
        withGuard(btnDelete, async () => {
            const deleted = await confirmDelete(current.id);
            if (deleted) {
                await closeLogs();
                showGrid();
            }
        });
    }

    const btnOpenFolder = document.getElementById('btn-open-folder');
    if (btnOpenFolder) {
        btnOpenFolder.onclick = () => openServerFolder(current.id);
    }
}

export function initServerDetail() {
    on(EVENTS.OPEN_SERVER, openServerDetail);
    initHeader();
    initFilesTab();
    initPluginsTab();
    initSettingsTab();
    initLogsTab();
    initUpdatesTab();
    initModsTab();
    initBackupsTab();
}

export async function openServerDetail(server) {
    current.id = server.id;
    current.type = server.server_type;
    current.mcVersion = server.mc_version;

    try { localStorage.setItem('lumineria.lastServerId', server.id); } catch { /* sin almacenamiento */ }
    if (titleEl) titleEl.innerText = server.display_name;
    if (badgeEl) badgeEl.innerText = `${server.server_type} ${server.mc_version}`;
    showBackupsFor(server);
    updateDetailStatus(server.status);

    const publishInput = document.getElementById('pw-publish-input');
    if (publishInput) publishInput.value = server.id;

    const portInput = document.getElementById('port-input');
    if (portInput) portInput.value = server.port;

    if (viewGrid) viewGrid.classList.add('hidden');
    const connView = document.getElementById('view-connection');
    if (connView) connView.classList.add('hidden');
    if (viewDetail) viewDetail.classList.remove('hidden');

    // "Solo pack": no hay servidor que arrancar ni consola que mirar.
    const packOnly = Boolean(server.pack_only);
    document.querySelectorAll('.server-only').forEach(el => el.classList.toggle('hidden', packOnly));

    const defaultTab = packOnly ? 'tab-packwiz' : 'tab-console';
    document.querySelector(`.tab-btn[data-tab="${defaultTab}"]`)?.click();

    if (packOnly) await closeLogs();
    else await openLogs(server.id);

    const isVelocity = server.server_type === 'velocity';
    const isModLoader = ['fabric', 'forge', 'neoforge', 'arclight'].includes(server.server_type);
    const usesDirectPlugins = !isModLoader;

    document.getElementById('tab-btn-packwiz')?.classList.toggle('hidden', isVelocity);
    document.getElementById('tab-btn-velocity-plugins')?.classList.toggle('hidden', !usesDirectPlugins);
    document.getElementById('card-update-mods-packwiz')?.classList.toggle('hidden', isVelocity);
    document.getElementById('card-update-plugins-velocity')?.classList.toggle('hidden', !usesDirectPlugins);

    if (usesDirectPlugins) listVelocityPlugins(server.id);
    if (!isVelocity) listPackwizMods(server.id);

    showFilesFor(server, isVelocity);
}

export function updateDetailStatus(status) {
    setBackupsServerStatus(status);
    if (!statusTextEl) return;
    const labels = {
        running: '🟢 En ejecución',
        stopped: '🔴 Detenido',
        restarting: '🟡 Reiniciando',
        missing: '⚠ Falta contenedor'
    };
    statusTextEl.innerText = labels[status] || status;
}
