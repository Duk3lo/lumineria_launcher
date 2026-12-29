import { initStudioSelection } from './ui/studioSelection.js';
import { renderPackQuota } from './ui/serverDetail/publish.js';
import { listen, invoke } from './core/tauri.js';
import { emit, EVENTS } from './core/events.js';
import { initTabs } from './ui/tabs.js';
import { initConnection, restoreLastConnection } from './features/connection.js';
import { initCreator } from './features/creator.js';
import { initServerDetail, appendPackwizLog, appendUpdateLog, renderPackwizMods, handleFilesListEvent, handleFileContentEvent, handleVelocityPluginsListEvent, refreshExplorers, renderBackups, refreshBackups } from './ui/serverDetail/index.js';
import { appendLine } from './features/logs.js';
import { renderServers } from './ui/serverList.js';
import { updateStatus } from './ui/status.js';
import { currentServerStore, serversStore, runtimesStore, setOperationBusy, current } from './core/appState.js';
import { initLockdown } from './ui/lockdown.js';
import { invoke_ws_action, listPackwizMods } from './features/actions.js';
import { initConfirmModal, showConfirm } from './ui/confirmModal.js';
import { toast, toastError, toastWarning } from './ui/toast.js';
import { initTrash, renderTrash, handleTrashedEvent, handleTrashRestoredEvent } from './ui/trash.js';
import { initGithubSession } from './features/github.js';
import { initPublishSettings, applyRemotePublishConfig  } from './ui/publishSettings.js';
import { initQuickStart, updateManager } from './ui/quickStart.js';
import { setPackActionsSupported } from './ui/packActions.js';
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
    // Al volver de un servidor cambia cuál es el «Último usado».
    currentServerStore.subscribe(() => renderServers(serversStore.get()));
    initLockdown();
    initTabs();
    initCreator();
    const methods = {
        mixed: ['Para jugar con cuentas Microsoft y locales, usá un servidor propio en una red privada. Instalá LumineriaMod compatible en el servidor y el puente en los clientes que deban verificarse con Microsoft. Las cuentas locales necesitan registro. Verificá la autenticación antes de invitar al grupo.'],
        lan: ['En el mundo, pulsá Esc → Abrir en LAN y anotá el puerto indicado. Tus amigos pueden entrar desde Multijugador → Conexión directa con la IP local del anfitrión y ese puerto. En un servidor dedicado usá su puerto configurado.'],
        tailscale: ['Para un grupo de hasta 6 usuarios en el plan personal, instalá Tailscale en cada equipo. Invitá a los jugadores a la misma red. Usá la IP de Tailscale del anfitrión y el puerto de Minecraft en Conexión directa. Al terminar, cerrá el mundo o detené el servidor.', 'https://tailscale.com/kb/1017/install'],
        zerotier: ['El plan personal admite 10 dispositivos. Creá una red privada, compartí su ID con tus amigos y autorizá sus dispositivos. Conectate a la IP administrada del anfitrión y al puerto de Minecraft. Retirá el acceso cuando termine la partida.', 'https://docs.zerotier.com/quickstart/'],
        e4mc: ['El anfitrión instala el mod compatible y abre su mundo en LAN. Compartí la dirección temporal solo con tus invitados. Cerrá el mundo para terminar. El túnel es público y se conservan los requisitos de autenticación.', 'https://modrinth.com/mod/e4mc'],
        essential: ['Requiere autenticación oficial. Con versiones compatibles, agregá a tus amigos en Essential y usá la opción de alojar un mundo e invitarlos. Cerrá el mundo para terminar.', 'https://essential.gg/en/wiki/start-hosting'],
    };

    const mode = document.getElementById('friends-mode');
    const link = document.getElementById('friends-link');
    mode.onchange = () => {
        const [help, url] = methods[mode.value];
        document.getElementById('friends-help').textContent = help;
        link.classList.toggle('hidden', !url);
        link.onclick = () => invoke('plugin:shell|open', { path: url }).catch(e => toastError(String(e)));
    };
    mode.onchange();
    initServerDetail();
    initConfirmModal();
    document.getElementById('btn-sync-published').onclick = () => {
        toast('Trayendo lo publicado…', 'info');
        invoke('sync_published').catch(e => toastError(String(e)));
    };
    initPublishSettings();
    initStudio();
    initStudioSelection();
    const projectFile = document.getElementById('project-file');
    const projectCode = document.getElementById('project-code');
    let exporting = false;
    function finishProject() {
        exporting = false;
        projectFile.disabled = !projectFile.dataset.ready;
        projectCode.disabled = !projectCode.dataset.ready;
        document.getElementById('project-status').textContent = '';
    }
    for (const button of [projectFile, projectCode]) {
        button.onclick = async () => {
            const id = current.id;
            const invitation = button === projectCode ? [Number(document.getElementById('invite-hours').value), Number(document.getElementById('invite-uses').value)] : null;
            if (exporting || !await showConfirm(`Se incluirán los mods de cliente y comunes, recursos y shaders de ${id}. Revisá los permisos de distribución. Se excluyen los ajustes personales y la configuración. Límite de 40 MiB.`, invitation ? 'Crear código del pack' : 'Exportar archivo')) return;
            if (current.id !== id || exporting) return;
            exporting = true;
            projectFile.disabled = projectCode.disabled = true;
            document.getElementById('project-status').textContent = 'Preparando una copia del pack…';
            try { await invoke('export_project', { id, invitation }); }
            catch (error) { finishProject(); toastError(String(error)); }
        };
    }
    const invite = document.getElementById("invite-code");
    const copyInvite = document.getElementById('invite-copy');
    const inviteStatus = document.getElementById('invite-status');
    const createInvite = document.getElementById('invite-new');
    let pendingInvite;
    function finishInvite() {
        clearTimeout(pendingInvite);
        pendingInvite = null;
        createInvite.disabled = invite.disabled;
        createInvite.textContent = 'Elegir archivo y compartir';
    }
    createInvite.onclick = async () => {
        createInvite.disabled = true;
        createInvite.textContent = 'Preparando…';
        try {
            const sent = await invoke('share_pack', {
                hours: Number(document.getElementById('invite-hours').value),
                uses: Number(document.getElementById('invite-uses').value),
            });
            if (!sent || !createInvite.disabled || invite.disabled) return finishInvite();
            createInvite.textContent = 'Generando código…';
            pendingInvite = setTimeout(() => {
                finishInvite();
                toastError('El agente no confirmó la creación del código.');
            }, 30000);
        } catch (error) {
            finishInvite();
            toastError(error.message || String(error));
        }
    };
    copyInvite.onclick = async () => {
        try {
            await navigator.clipboard.writeText(invite.value);
            copyInvite.textContent = '✓ Copiado';
        } catch {
            invite.select();
            toast('Código seleccionado. Copialo con Ctrl+C o ⌘C.', 'info');
        }
    };
    invite.oninput = () => {
        copyInvite.textContent = 'Copiar código';
        copyInvite.disabled = true;
        inviteStatus.textContent = '';
    };
    for (const action of ['check', 'revoke']) {
        document.getElementById('invite-' + action).onclick = () => invoke('manage_invite', {
            code: invite.value.trim().toUpperCase(), revoke: action === 'revoke',
        }).catch(e => toastError(e.message || String(e)));
    }
    invite.onclick = () => invite.select();
    initTrash();

    // El agente cerró la conexión por su cuenta: mismo camino que un fallo de petición.
    function capabilities(list = []) {
        document.getElementById('ps-scan').dataset.supported = String(list.includes('studio_selection'));
        document.getElementById('ps-scan').dataset.pages = String(list.includes('pack_catalog'));
        document.getElementById('btn-sync-published').classList.toggle('hidden', !list.includes('published_sync'));
        setPackActionsSupported(list.includes('pack_catalog'));
        document.getElementById('project-mode').dataset.supported = String(list.includes('project_modes'));
        const invites = list.includes('pack_invites');
        projectFile.dataset.ready = list.includes('pack_server') ? 'yes' : '';
        projectCode.dataset.ready = invites && projectFile.dataset.ready ? 'yes' : '';
        finishProject();
        document.getElementById('pack-create-server').dataset.supported = String(list.includes('pack_server'));
        for (const id of ['invite-new', 'invite-code', 'invite-check', 'invite-revoke', 'invite-uses', 'invite-hours']) {
            document.getElementById(id).disabled = !invites;
        }
        finishInvite();
        invite.value = '';
        copyInvite.disabled = true;
        document.getElementById('invite-status').textContent = invites ? '' : 'El agente debe admitir invitaciones y tener habilitado el servidor web.';
        const bridge = document.getElementById('pw-bridge');
        bridge.disabled = !list.includes('event_bridge');
        bridge.value = '';
        document.getElementById('bridge-status').textContent = bridge.disabled ? 'Este agente no anuncia soporte para el puente.' : 'Colocá el JAR compatible en puentes/ del agente. En Fabric incluí Fabric API en el pack.';
    }
    const githubSession = initGithubSession(text => toastWarning(text));
    capabilities();
    await listen("agent-connection-lost", () => {
        capabilities();
        githubSession([]);
        emit(EVENTS.CONNECTION_LOST);
    });

    await listen("server-event", (event) => {
        const data = event.payload;

        if (data.type === "welcome") {
            capabilities(data.capabilities);
            githubSession(data.capabilities || []);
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
            // El agente los envía cada pocos segundos: sin cambios no se repinta nada.
            if (JSON.stringify(data.servers) !== JSON.stringify(serversStore.get())) serversStore.set(data.servers);
        } else if (data.type === "synced") {
            data.changes.forEach(line => toast(line, 'success'));
            data.warnings.forEach(line => toastWarning(line));
            if (!data.changes.length && !data.warnings.length) toast('Todo está al día con lo publicado', 'success');
            if (data.changes.length) {
                invoke_ws_action({ type: "list_servers" });
                if (current.id) {
                    listPackwizMods(current.id);
                    refreshExplorers();
                }
            }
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
                toast(data.message, data.message.includes('⚠️') ? 'warning' : 'success');
                if (current.id) appendUpdateLog(data.message);
                else console.log("Operación completada:", data.message);
            }
            invoke_ws_action({ type: "list_servers" });
            if (current.id) listPackwizMods(current.id);
        } else if (data.type === "error") {
            emit(EVENTS.AGENT_ERROR, data.message);
            if (exporting) finishProject();
            if (pendingInvite) finishInvite();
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
            emit(EVENTS.PACK_MODS, data);
            if (data.id === current.id) {
                renderPackwizMods(data.mods);
                renderPackQuota(data.id, data.quota);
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
        } else if (data.type === "project_file") {
            if (!exporting) return;
            finishProject();
            invoke('save_project', { dataBase64: data.data_base64 })
                .then(saved => { if (saved) toast('Modpack guardado.', 'info'); })
                .catch(error => toastError(String(error)));
        } else if (data.type === "pack_invite") {
            finishProject();
            finishInvite();
            copyInvite.textContent = 'Copiar código';
            copyInvite.disabled = data.revoked || data.remaining === 0;
            invite.value = data.code;
            document.getElementById("invite-status").textContent = data.revoked ? "Código revocado." : data.title + " · Vence en " + data.minutes + " min · Canjes usados " + data.downloads + " · Disponibles " + (data.remaining ?? "∞");
            invite.select();
        } else if (data.type === "publish_config") {
            applyRemotePublishConfig(data);
            applyStudioDestination(data);
        } else if (data.type === "studio") {
            applyStudio(data);
        }
    });

    // Antes de conectar: el agente local no puede estar en marcha al actualizar.
    await updateManager(text => toast(text, 'info', { duration: 600000 }))
        .catch(e => toastWarning('No se pudo actualizar el Manager: ' + e));
    initConnection();
    initQuickStart();
    await restoreLastConnection();
});