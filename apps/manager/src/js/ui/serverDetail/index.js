import { showProjectMode } from './mode.js';
import { projectMode } from '../../features/projectMode.js';
import { setServerStatus, initActionState } from './actionState.js';
import { serversStore, current, setCurrentServer, clearCurrentServer } from '../../core/appState.js';
import {
    sendAction, confirmDelete, openServerFolder, listVelocityPlugins, listPackwizMods,
} from '../../features/actions.js';
import { openLogs, closeLogs } from '../../features/logs.js';
import { withGuard } from '../guard.js';
import { showConfirm } from '../confirmModal.js';
import { EVENTS, on } from '../../core/events.js';
import { initFilesTab, showFilesFor } from './files.js';
import { initPluginsTab } from './plugins.js';
import { initSettingsTab } from './settings.js';
import { initLogsTab } from './logs.js';
import { initUpdatesTab } from './updates.js';
import { initModsTab } from './mods.js';
import { syncDiscoverAvailability } from './discover.js';
import { initBackupsTab, showBackupsFor, setBackupsServerStatus } from './backups.js';
import { initPublishTab } from './publish.js';

export { handleFilesListEvent, handleFileContentEvent, refreshExplorers } from './files.js';
export { handleVelocityPluginsListEvent } from './plugins.js';
export { appendPackwizLog, appendUpdateLog } from './logs.js';
export { renderPackwizMods } from './mods.js';
export { renderBackups, refreshBackups } from './backups.js';


const viewGrid = document.getElementById('view-grid');
const viewDetail = document.getElementById('view-server-detail');

// Elementos del DOM
const titleEl = document.getElementById('detail-title');
const badgeEl = document.getElementById('detail-badge');
const statusTextEl = document.getElementById('detail-status-text');

// Vuelve a la lista de servidores.
function showGrid() {
    clearCurrentServer();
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
    if (btnStop) {
        withGuard(btnStop, async () => {
            // Al terminar la parada se vuelven a pedir las últimas líneas: incluyen los logs de cierre.
            if (await sendAction('stop_server', current.id)) setTimeout(() => openLogs(current.id), 1000);
        });
    }

    const btnKill = document.getElementById('btn-detail-kill');
    if (btnKill) {
        withGuard(btnKill, async () => {
            const ok = await showConfirm(
                'Kill mata el servidor al instante, sin guardar el mundo ni cerrar ordenadamente.\nPuedes perder el progreso reciente. Usa Detener salvo que esté colgado.',
                'Forzar apagado (Kill)',
                { danger: true, confirmLabel: 'Matar servidor' }
            );
            if (!ok) return;
            if (await sendAction('kill_server', current.id)) setTimeout(() => openLogs(current.id), 1000);
        });
    }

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
    initActionState();
    // Cada lista de servidores del agente actualiza el estado y el icono del servidor abierto.
    serversStore.subscribe(syncCurrentServer);
    initHeader();
    initFilesTab();
    initPluginsTab();
    initSettingsTab();
    initLogsTab();
    initUpdatesTab();
    initModsTab();
    initBackupsTab();
    initPublishTab();
}

export async function openServerDetail(server) {
    lastStatus = null;
    lastMode = projectMode(server);
    showProjectMode(server);
    setCurrentServer({ id: server.id, type: server.server_type, mcVersion: server.mc_version, icon: server.icon ?? null });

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
    const byId = id => document.getElementById(id);
    byId('pack-toolbar').classList.toggle('hidden', !packOnly && !server.has_pack);
    const create = byId('pack-create-server');
    create.classList.toggle('hidden', !packOnly);
    create.pack = server;
    create.disabled = create.dataset.supported !== 'true' || !server.engine_build;
    create.title = create.disabled ? 'Actualizá el agente y comprobá la versión del cargador.' : 'Usar una copia independiente de esta versión';
    byId('pack-publish').onclick = () => byId('tab-btn-publish').click();
    byId('pack-share').onclick = () => {
        byId('tab-btn-publish').click();
        const summary = byId('invite-summary');
        summary.parentElement.open = true;
        summary.scrollIntoView({ block: 'center' });
    };
    byId('invite-summary').parentElement.open = false;
    byId('invite-code').value = '';
    byId('invite-copy').disabled = true;
    if (!byId('invite-code').disabled) byId('invite-status').textContent = '';
    byId('pw-visible').checked = true;
    byId('pw-visible').dispatchEvent(new Event('change'));
    byId('pw-bridge').value = '';
    for (const id of ['pw-publish-featured', 'pw-publish-server-address', 'pw-publish-server-port', 'pw-publish-image']) {
        const input = byId(id);
        if (input.type === 'checkbox') input.checked = false;
        else input.value = '';
        delete input.dataset.touched;
    }
    byId('btn-pw-sync-server').classList.toggle('hidden', packOnly);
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
    syncDiscoverAvailability();

    if (usesDirectPlugins) listVelocityPlugins(server.id);
    if (!isVelocity) listPackwizMods(server.id);

    showFilesFor(server, isVelocity);
}

let lastStatus = null;
let lastMode = null;

function syncCurrentServer(servers) {
    if (!current.id) return;
    const match = servers.find(s => s.id === current.id);
    if (!match) return;
    if (projectMode(match) !== lastMode) {
        void openServerDetail(match);
        return;
    }
    if (match.status !== lastStatus) showProjectMode(match);
    setCurrentServer({ icon: match.icon ?? null });
    updateDetailStatus(match.status);
}

export function updateDetailStatus(status) {
    setBackupsServerStatus(status);
    setServerStatus(status);
    // El contenedor acaba de aparecer (instalación o reparación): ahora sí hay registros.
    if (lastStatus === 'missing' && status !== 'missing' && current.id) openLogs(current.id);
    lastStatus = status;
    if (!statusTextEl) return;
    const labels = {
        running: 'En ejecución',
        stopped: 'Detenido',
        restarting: 'Reiniciando',
        missing: 'Falta contenedor'
    };
    statusTextEl.innerText = labels[status] || status;
    statusTextEl.classList.toggle('on', status === 'running');
    statusTextEl.classList.toggle('off', status === 'stopped' || status === 'missing');
}
