import { listen } from './core/tauri.js';
import { emit, EVENTS } from './core/events.js';
import { initTabs } from './ui/tabs.js';
import { initConnection, restoreLastConnection } from './features/connection.js';
import { initCreator } from './features/creator.js';
import { initServerDetail, appendPackwizLog, appendUpdateLog, renderPackwizMods, handleFilesListEvent, handleFileContentEvent, handleVelocityPluginsListEvent, refreshExplorers, renderBackups, refreshBackups } from './ui/serverDetail/index.js';
import { appendLine } from './features/logs.js';
import { renderServers } from './ui/serverList.js';
import { updateStatus } from './ui/status.js';
import { serversStore, runtimesStore, setOperationBusy, current } from './core/appState.js';
import { initLockdown } from './ui/lockdown.js';
import { invoke_ws_action, listPackwizMods } from './features/actions.js';
import { initConfirmModal } from './ui/confirmModal.js';
import { toast, toastError } from './ui/toast.js';
import { initTrash, renderTrash, handleTrashedEvent, handleTrashRestoredEvent } from './ui/trash.js';
import { initPublishSettings, applyRemotePublishConfig  } from './ui/publishSettings.js';
import { initStudio, applyStudio, applyStudioDestination } from './ui/studio.js';

function setProgress(pct, label) {
    const wrap = document.getElementById('progress-wrap');
    if (!wrap) return;
    if (pct === null) {
        wrap.classList.add('hidden');
        return;
    }
    const value = Math.max(0, Math.min(100, Number(pct) || 0));
    wrap.classList.remove('hidden');
    document.getElementById('progress-label').textContent = `${label} (${value}%)`;
    document.getElementById('progress-bar').style.width = `${value}%`;
    document.getElementById('progress-track').setAttribute('aria-valuenow', String(value));
}

const CONTAINER_RUNTIMES = ['podman', 'docker'];

function showRuntimeBanner(show) {
    document.getElementById('runtime-banner').classList.toggle('hidden', !show);
}

// Aviso persistente si el agente no tiene podman ni docker. Un agente antiguo
// no informa de sus runtimes (lista vacía): solo trabaja con contenedores.
function applyRuntimes(runtimes) {
    const hasContainers = runtimes.some(r => CONTAINER_RUNTIMES.includes(r));
    showRuntimeBanner(runtimes.length > 0 && !hasContainers);
}


document.addEventListener("DOMContentLoaded", async () => {
    runtimesStore.subscribe(applyRuntimes);
    serversStore.subscribe(renderServers);
    initLockdown();
    initTabs();
    initCreator();
    initConnection();
    initServerDetail();
    initConfirmModal();
    initPublishSettings();
    initStudio();
    initTrash();

    // El agente cerró la conexión por su cuenta: mismo camino que un fallo de petición.
    await listen("agent-connection-lost", () => emit(EVENTS.CONNECTION_LOST));

    await listen("server-event", (event) => {
        const data = event.payload;

        if (data.type === "welcome") {
            runtimesStore.set(data.runtimes || []);
        } else if (data.type === "activity") {
            // `toast` escribe el texto como texto, nunca como HTML.
            const where = data.server ? ` (${data.server})` : '';
            toast(`${data.user} pidió ${data.action}${where}`, 'info');
            invoke_ws_action({ type: "list_servers" });
            if (current.id && data.server === current.id) {
                listPackwizMods(current.id);
                refreshExplorers();
                refreshBackups();
            }
        } else if (data.type === "runtime_unavailable") {
            showRuntimeBanner(true);
            toastError(data.message, 'No hay runtime de contenedores');
        } else if (data.type === "servers") {
            serversStore.set(data.servers);
        } else if (data.type === "install_progress") {
            updateStatus(`[${data.percentage}%] ${data.step}`, "#fab387");
            setProgress(data.percentage, data.step);
            setOperationBusy(data.percentage < 100);
            if (data.id === "packwiz" && data.percentage >= 100) {
                updateStatus("Conectado", "#a6e3a1");
                setProgress(null);
                toast(data.step, 'success');
            }
            if (current.id) appendUpdateLog(`[${data.percentage}%] ${data.step}`);
        } else if (data.type === "ack") {
            setOperationBusy(false);
            updateStatus("Conectado", "#a6e3a1");
            setProgress(null);
            if (data.message) {
                toast(data.message, 'success');
                if (current.id) appendUpdateLog(data.message);
                else console.log("Operación completada:", data.message);
            }
            invoke_ws_action({ type: "list_servers" });
            if (current.id) listPackwizMods(current.id);
        } else if (data.type === "error") {
            setOperationBusy(false);
            updateStatus("Error: " + data.message, "#f38ba8");
            setProgress(null);
            toastError(data.message, 'El agente informó de un problema');
            if (current.id) appendUpdateLog(`Error: ${data.message}`);
        } else if (data.type === "log_line") {
            if (data.id === current.id) {
                appendLine(data.line);
            }
        } else if (data.type === "packwiz_log") {
            if (data.id === current.id) {
                appendPackwizLog(data.line);
                appendUpdateLog(data.line);
            }
        } else if (data.type === "packwiz_mods_list") {
            if (data.id === current.id) {
                renderPackwizMods(data.mods);
            }
        } else if (data.type === "console_response") {
            if (data.id === current.id) {
                appendLine(data.response);
            }
        } else if (data.type === "packwiz_files_list") {
            handleFilesListEvent(data);
        } else if (data.type === "file_content") {
            handleFileContentEvent(data);
        } else if (data.type === "velocity_plugins_list") {
            handleVelocityPluginsListEvent(data);
        } else if (data.type === "trash_list") {
            renderTrash(data.items);
        } else if (data.type === "trashed") {
            handleTrashedEvent(data.item);
        } else if (data.type === "trash_restored") {
            handleTrashRestoredEvent();
            if (current.id) {
                refreshExplorers();
                refreshBackups();
            }
        } else if (data.type === "backup_list") {
            renderBackups(data);
        } else if (data.type === "publish_config") {
            applyRemotePublishConfig(data);
            applyStudioDestination(data);
        } else if (data.type === "studio") {
            applyStudio(data);
        }
    });

    await restoreLastConnection();
});