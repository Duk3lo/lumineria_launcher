import { configureFriends } from './friends.js';
import { configureLibrary } from "./library.js";
import { configureMaintenance } from './maintenance.js';
import { configureBatch } from './batch.js';
import { openPackExport } from './exportPack.js';
import { getProfiles, deleteProfileFromDisk, syncSingleProfileFromDatabase, saveProfileToDisk } from '../../core/state.js';
import { invoke, listen } from '../../core/tauri.js';
import { iniciarJuego, abrirCarpetaInstancia, sincronizarModpack, isSyncing, prepararCliente, requestCancelPreparation } from './launcher.js';
import { renderModsForInstance } from './mods.js';
import { renderResourcePacksForInstance } from './resourcePacks.js';
import { drawProfiles } from '../../ui/ui.js';
import { isRunning, subscribeInstance } from '../../core/instanceState.js';
import { showAlert, showConfirm } from '../../ui/dialogs.js';
import { icon } from '../../core/icons.js';

export let currentDetailProfileId = null;
let currentDetailIsLocal = false;
let currentDetailLocalProfile = null;

export const INSTANCE_STATE = {};


const viewGrid = document.getElementById('view-grid');
const viewInstance = document.getElementById('view-instance');
const btnBack = document.getElementById('btn-back-grid');
const title = document.getElementById('instance-detail-title');
const btnPlayKill = document.getElementById('btn-instance-play');
const btnUpdate = document.getElementById('btn-instance-update');
const btnDelete = document.getElementById('btn-instance-delete');
const statusText = document.getElementById('instance-status-text');
const logsOutput = document.getElementById('instance-logs-output');
const btnCheckDb = document.getElementById('btn-instance-check-db');

let lastManualAction = 0;
const MANUAL_ACTION_COOLDOWN_MS = 4000;
const AUTO_CHECK_INTERVAL_MS = 24 * 60 * 60 * 1000;

function debeAutoVerificar(profile) {
    if (!profile) return false;
    if (!profile.last_checked_at) return true;
    return (Date.now() - profile.last_checked_at) >= AUTO_CHECK_INTERVAL_MS;
}

async function marcarComprobado(profileId) {
    const profile = getProfiles()[profileId];
    if (!profile) return;
    profile.last_checked_at = Date.now();
    await saveProfileToDisk(profileId, profile);
}

function puedeAccionar() {
    const now = Date.now();
    if (now - lastManualAction < MANUAL_ACTION_COOLDOWN_MS) return false;
    lastManualAction = now;
    return true;
}

function getCurrentProfile() {
    return currentDetailIsLocal ? currentDetailLocalProfile : getProfiles()[currentDetailProfileId];
}

export function initInstanceDetail() {
    btnBack.addEventListener('click', () => {
        viewInstance.classList.add('hidden');
        viewGrid.classList.remove('hidden');
        currentDetailProfileId = null;
        currentDetailIsLocal = false;
        currentDetailLocalProfile = null;
    });

    btnPlayKill.addEventListener('click', async () => {
        if (!currentDetailProfileId) return;
        if (isRunning(currentDetailProfileId)) {
            await invoke('kill_instance', { profileId: currentDetailProfileId });
            return;
        }
        if (btnPlayKill.dataset.mode === 'cancel-prep') {
            requestCancelPreparation(currentDetailProfileId);
            await invoke('cancel_preparation', { profileId: currentDetailProfileId });
            btnPlayKill.innerText = "Cancelando...";
            btnPlayKill.disabled = true;
            return;
        }
        iniciarJuego(currentDetailProfileId, false, currentDetailIsLocal, currentDetailLocalProfile);
    });

    btnUpdate?.addEventListener('click', async () => {
        if (!currentDetailProfileId || !puedeAccionar()) return;
        await runSyncForCurrentInstance({ checkDatabase: false });
    });

    document.getElementById('btn-open-folder-detail').addEventListener('click', () => {
        abrirCarpetaInstancia(currentDetailProfileId);
    });

    btnDelete?.addEventListener('click', async () => {
        if (!currentDetailProfileId) return;
        const id = currentDetailProfileId;
        const isLocal = currentDetailIsLocal;
        const profile = getCurrentProfile();
        const profileName = profile?.title || 'esta instancia';

        const confirmado = await showConfirm(
            isLocal
                ? `¿Eliminar "${profileName}" de tu carpeta .minecraft real? Esto borra la versión instalada directamente de tu instalación de Minecraft, no solo de este launcher.`
                : `¿Eliminar "${profileName}" permanentemente? Se borrará la carpeta de la instancia y no se podrá deshacer.`
        );
        if (!confirmado) return;

        try {
            if (isLocal) {
                await invoke('delete_vanilla_version', { versionId: id });
            } else {
                await deleteProfileFromDisk(id);
            }
            document.getElementById('btn-back-grid').click();
            drawProfiles();
        } catch (e) {
            await showAlert("Error al eliminar: " + e);
        }
    });

    const tabBtns = document.querySelectorAll('.tab-btn[data-tab]');
    const tabPanes = document.querySelectorAll('.tab-pane');

    tabBtns.forEach(btn => {
        btn.addEventListener('click', () => {
            tabBtns.forEach(b => b.classList.remove('active'));
            tabPanes.forEach(p => p.classList.add('hidden'));
            btn.classList.add('active');
            const targetId = btn.dataset.tab;
            document.getElementById(targetId).classList.remove('hidden');
            if (targetId === 'tab-mods' && currentDetailProfileId) {
                renderModsForInstance(currentDetailProfileId);
            }
            if ((targetId === 'tab-resourcepacks' || targetId === 'tab-shaders') && currentDetailProfileId) {
                renderResourcePacksForInstance(currentDetailProfileId, targetId.slice(4), getCurrentProfile()?.mc_version);
            }
        });
    });

    let logsFlushQueued = false;

    listen('game-log', (event) => {
        const { id, line } = event.payload;
        if (!INSTANCE_STATE[id]) INSTANCE_STATE[id] = { logs: [] };

        const state = INSTANCE_STATE[id];
        state.logs.push(line);
        if (state.logs.length > 2000) state.logs.shift();

        if (currentDetailProfileId === id && !logsFlushQueued) {
            logsFlushQueued = true;
            requestAnimationFrame(() => {
                logsFlushQueued = false;
                logsOutput.textContent = INSTANCE_STATE[id].logs.join('\n') + '\n';
                logsOutput.scrollTop = logsOutput.scrollHeight;
            });
        }
    });

    // Única suscripción al estado de las instancias (fuente: instanceState.js).
    // Fase anterior por id, para detectar la transición a 'running' y reiniciar los logs.
    const fasePrevia = new Map();
    subscribeInstance((id, st) => {
        const previa = fasePrevia.get(id);
        fasePrevia.set(id, st.phase);
        if (previa === st.phase) return; // solo cambios de fase, no ticks de progreso

        if (st.phase === 'running' && previa !== 'running') {
            INSTANCE_STATE[id] = { logs: [] };
            if (currentDetailProfileId === id) logsOutput.textContent = '';
        }

        if (id !== currentDetailProfileId) return;
        if (st.phase === 'running') btnPlayKill.dataset.mode = '';
        updatePlayKillButton(id);
        // Mientras se instalan mods no se puede jugar desde el detalle (la tarjeta se pinta sola desde ui.js).
        btnPlayKill.disabled = st.phase === 'syncing';
    });


    btnCheckDb?.addEventListener('click', async () => {
        const profile = getCurrentProfile();
        if (!currentDetailProfileId || !profile?.is_official || !puedeAccionar()) return;

        setBusyState(true);
        statusText.innerText = "Consultando base de datos oficial...";

        try {
            const changed = await syncSingleProfileFromDatabase(currentDetailProfileId);
            await marcarComprobado(currentDetailProfileId);

            if (changed) {
                await intentarPrepararCliente(currentDetailProfileId, getCurrentProfile(), { rethrow: true });
                if (getCurrentProfile()?.packwiz_url) {
                    statusText.innerText = "Sincronizando mods...";
                    await sincronizarModpack(currentDetailProfileId, { silent: true });
                }
                statusText.innerText = "¡Actualizado! Lista para jugar con la nueva versión.";
                drawProfiles();
            } else {
                statusText.innerText = "Todo actualizado: Lista para jugar.";
            }
        } catch (e) {
            statusText.innerText = `${e.message}`;
        } finally {
            setTimeout(() => updatePlayKillButton(currentDetailProfileId), 4000);
            setBusyState(false);
        }
    });
}

export function setInstancePreparing(profileId, isPreparing) {
    if (currentDetailProfileId !== profileId) return;
    if (isPreparing) {
        btnPlayKill.innerText = "Cancelar preparación";
        btnPlayKill.classList.add('btn-kill');
        btnPlayKill.dataset.mode = 'cancel-prep';
        statusText.innerText = "Preparando instancia...";
    } else {
        btnPlayKill.dataset.mode = '';
        updatePlayKillButton(profileId);
    }
}

export function openInstanceDetail(profileId, isLocal = false, localProfile = null) {
    currentDetailProfileId = profileId;
    currentDetailIsLocal = isLocal;
    currentDetailLocalProfile = localProfile;
    const profile = getCurrentProfile();

    if (!INSTANCE_STATE[profileId]) {
        INSTANCE_STATE[profileId] = { logs: [] };
    }

    if (profile) configureFriends(profileId, profile, isLocal);
    title.innerText = profile?.title || profileId;
    const visibility = document.getElementById("presence-mode");
    const server = document.getElementById("presence-server");
    visibility.value = localStorage.getItem("lum.presence." + profileId) || "detailed";
    server.checked = localStorage.getItem("lum.shareServer." + profileId) !== "false";
    const query = document.getElementById("presence-query");
    query.checked = localStorage.getItem("lum.queryServer." + profileId) !== "false";
    query.onchange = () => localStorage.setItem("lum.queryServer." + profileId, String(query.checked));
    server.oninput = previewPresence;
    function previewPresence() {
        query.disabled = visibility.value !== "detailed" || !server.checked;
        server.disabled = visibility.value !== "detailed";
        const details = visibility.value === "detailed" ? " · Actividad del juego cuando esté disponible" : "";
        document.getElementById("presence-preview").textContent = "Al próximo inicio · " + (visibility.value === "off" ? "Actividad oculta" : "Jugando " + title.innerText + " · Minecraft " + profile.mc_version + details);
    }
    visibility.onchange = () => { localStorage.setItem("lum.presence." + profileId, visibility.value); previewPresence(); };
    server.onchange = () => localStorage.setItem("lum.shareServer." + profileId, String(server.checked));
    previewPresence();
    configureLibrary(profileId, !isLocal && !profile?.is_official && !profile?.packwiz_url);
    configureMaintenance(profileId, isLocal ? null : profile, () => {
        if (profileId === currentDetailProfileId) document.querySelector('.tab-btn.active[data-tab]')?.click();
    });
    configureBatch(profileId, isLocal ? null : profile, folder => {
        if (profileId !== currentDetailProfileId) return;
        return folder === "mods" ? renderModsForInstance(profileId)
            : renderResourcePacksForInstance(profileId, folder === "shaderpacks" ? "shaders" : folder, profile.mc_version);
    });
    document.getElementById("btn-export-pack").onclick = () => openPackExport(profileId, profile);
    logsOutput.textContent = INSTANCE_STATE[profileId].logs.join('\n') + (INSTANCE_STATE[profileId].logs.length > 0 ? '\n' : '');
    logsOutput.scrollTop = logsOutput.scrollHeight;

    const hasPackwiz = !!profile?.packwiz_url;
    if (btnUpdate) btnUpdate.classList.toggle('hidden', !hasPackwiz);

    const isOfficial = profile?.is_official === true;
    if (btnCheckDb) btnCheckDb.classList.toggle('hidden', !isOfficial);

    const gpuShadersBlock = document.getElementById('gpu-shaders-block');
    if (gpuShadersBlock) gpuShadersBlock.classList.toggle('hidden', isLocal);

    updatePlayKillButton(profileId);

    const defaultTab = document.querySelector('.tab-btn[data-tab="tab-logs"]');
    if (defaultTab) defaultTab.click();

    viewGrid.classList.add('hidden');
    viewInstance.classList.remove('hidden');

    if (!isLocal && (hasPackwiz || isOfficial) && !isSyncing(profileId) && debeAutoVerificar(profile)) {
        runSyncForCurrentInstance({ silent: true });
    }
}

async function runSyncForCurrentInstance({ silent = false, checkDatabase = true } = {}) {
    const profileId = currentDetailProfileId;
    if (!profileId) return;
    const profile = getCurrentProfile();
    if (!profile) return;

    setBusyState(true);
    if (!silent) statusText.innerText = "Comprobando actualizaciones...";

    try {
        let changed = false;

        if (checkDatabase && profile.is_official) {
            if (!silent) statusText.innerText = "Comprobando cliente en la base de datos...";
            try { changed = await syncSingleProfileFromDatabase(profileId); } catch (e) { }
        }

        if (changed) {
            await intentarPrepararCliente(profileId, profile, { silent });
        }

        if (profile.packwiz_url) {
            if (!silent) statusText.innerText = "Sincronizando mods...";
            await sincronizarModpack(profileId, { silent: true });
        }

        if (checkDatabase) await marcarComprobado(profileId);

        if (currentDetailProfileId === profileId) {
            statusText.innerText = changed
                ? "Instancia y mods actualizados a la última versión."
                : "Todo está actualizado y listo.";
            if (changed) drawProfiles();
        }
    } catch (e) {
        console.warn('Error al actualizar la instancia:', e);
        if (currentDetailProfileId === profileId) {
            if (e?.isConnectionError) {
                statusText.innerText = "Sin conexión a la base de datos de mods.";
            } else if (!silent) {
                statusText.innerText = `Error al actualizar: ${e.message || e}`;
            }
        }
    } finally {
        setBusyState(false);
        if (currentDetailProfileId === profileId) {
            setTimeout(() => updatePlayKillButton(profileId), 3000);
        }
    }
}

function setBusyState(busy) {
    if (btnPlayKill) btnPlayKill.disabled = busy;
    if (btnDelete) btnDelete.disabled = busy;
    if (btnCheckDb) btnCheckDb.disabled = busy;
    if (btnUpdate) {
        btnUpdate.disabled = busy;
        btnUpdate.replaceChildren(icon(busy ? 'loader' : 'refresh-cw'), busy ? ' Actualizando...' : ' Actualizar paquetes');
        btnUpdate.classList.toggle('is-busy', busy);
    }
}

async function intentarPrepararCliente(profileId, profile, { silent = false, rethrow = false } = {}) {
    if (!silent) statusText.innerText = "Descargando nueva versión del cliente...";
    try {
        await prepararCliente(profileId, profile);
    } catch (e) {
        console.warn('No se pudo preparar el nuevo cliente:', e);
        if (rethrow) throw e;
    }
}

function updatePlayKillButton(profileId) {
    btnPlayKill.disabled = false;
    if (isRunning(profileId)) {
        btnPlayKill.innerText = "Detener / Kill";
        btnPlayKill.classList.add('btn-kill');
        statusText.innerText = "Jugando…";
    } else {
        btnPlayKill.innerText = "Jugar";
        btnPlayKill.classList.remove('btn-kill');
        statusText.innerText = "Lista para jugar";
    }
}
