import {
    getProfiles,
    setProfileSelection,
    getSettings,
    loadSettings,
    saveSettings,
    getSystemRamMb,
    getInstanceStatus,
    deleteProfileFromDisk
} from '../core/state.js';
import { invoke, listen } from '../core/tauri.js';
import { createSafeImage } from '../core/domSafety.js';

import { showAlert, showConfirm } from './dialogs.js';
import { icon } from '../core/icons.js';

const statusText = document.getElementById('status-text');
const profilesGrid = document.getElementById('profiles-grid');

const runningInstances = new Set();
const cardProgressState = new Map();

export function isInstanceRunning(id) {
    return runningInstances.has(id);
}

export function setCardRunningState(id, isRunning) {
    if (isRunning) runningInstances.add(id);
    else runningInstances.delete(id);

    const playBtn = document.getElementById(`play-btn-${id}`);
    if (!playBtn) return;
    playBtn.innerText = isRunning ? 'Detener' : 'Jugar';
    playBtn.classList.toggle('btn-kill', isRunning);
    playBtn.dataset.action = isRunning ? 'kill' : 'play';
}

export function initInstanceEventListeners() {
    listen('game-started', (event) => setCardRunningState(event.payload.id, true));
    listen('game-stopped', (event) => {
        setCardRunningState(event.payload.id, false);
        refreshCardStatus(event.payload.id);
    });
}

export function updateStatus(text) {
    if (statusText) statusText.innerText = text;
    document.dispatchEvent(new CustomEvent('lumineria:status', { detail: { text } }));
}

let currentViewType = 'custom';
let lastGridSignature = null;
let drawToken = 0;

function buildSkeleton() {
    const skeleton = document.createElement('div');
    skeleton.className = 'profiles-loading';
    for (let i = 0; i < 3; i++) {
        const card = document.createElement('div');
        card.className = 'skeleton-card';
        skeleton.appendChild(card);
    }
    return skeleton;
}

export async function drawProfiles(type = null) {
    if (type) currentViewType = type;
    else type = currentViewType;

    if (!profilesGrid) return;
    closeAllDropdowns();
    const token = ++drawToken;

    let items = {};
    let isVanillaLocal = false;
    if (type === 'custom') {
        items = getProfiles();
    } else if (type === 'local') {
        isVanillaLocal = true;
        if (lastGridSignature === null || !lastGridSignature.startsWith('local:')) {
            profilesGrid.replaceChildren(buildSkeleton());
        }
        try {
            items = await invoke('get_installed_vanilla_versions');
        } catch (e) {
            console.warn("No se pudieron buscar versiones de .minecraft:", e);
        }
        if (token !== drawToken) return; // llegó una petición más reciente
    }

    const ids = Object.keys(items);
    // Si nada cambió respecto a lo ya pintado, no se reconstruye la lista.
    const signature = `${type}:${JSON.stringify(items)}`;
    if (signature === lastGridSignature && profilesGrid.querySelector('.profile-card')) {
        refreshAllCardStatuses(ids);
        return;
    }
    lastGridSignature = signature;

    const fragment = document.createDocumentFragment();
    if (ids.length > 0) {
        fragment.appendChild(buildSection(
            type === 'custom' ? "Mis Instancias Personalizadas" : "Detectado en .minecraft (PC)",
            items, isVanillaLocal));
    } else {
        const emptyMsg = document.createElement('p');
        emptyMsg.className = 'mods-empty-state';
        emptyMsg.textContent = type === 'custom'
            ? 'No hay instancias. ¡Crea una nueva o instala una oficial!'
            : 'No se detectaron instancias en tu carpeta .minecraft.';
        fragment.appendChild(emptyMsg);
    }
    profilesGrid.replaceChildren(fragment);

    refreshAllCardStatuses(ids);
    ids.forEach(id => applyCardProgressDOM(id));
}

function buildSection(title, items, isVanillaLocal) {
    const fragment = document.createDocumentFragment();
    const header = document.createElement('h2');
    header.className = 'section-title';
    header.textContent = title;
    fragment.appendChild(header);

    // Actualización por id: las tarjetas cuyo perfil no cambió se reutilizan
    // (conservan progreso y estado); solo se vuelven a renderizar las modificadas.
    const existing = new Map();
    profilesGrid.querySelectorAll('.profile-card').forEach(c => existing.set(c.dataset.profileId, c));

    Object.keys(items).forEach(id => {
        const sig = `${isVanillaLocal ? 'L' : 'C'}:${JSON.stringify(items[id])}`;
        const prev = existing.get(id);
        fragment.appendChild(prev && prev._sig === sig ? prev : renderCard(id, items[id], isVanillaLocal, sig));
    });
    return fragment;
}

const DANGER_COLOR = '#f87171';

function span(className, text) {
    const el = document.createElement('span');
    el.className = className;
    if (text !== undefined) el.textContent = text;
    return el;
}

function menuButton(action, iconName, text, color) {
    const btn = document.createElement('button');
    btn.dataset.action = action;
    if (color) btn.style.color = color;
    btn.append(icon(iconName), text);
    return btn;
}

function buildTitleRow(id, profile, isVanillaLocal) {
    const row = document.createElement('div');
    row.className = 'profile-title-row';

    const h3 = document.createElement('h3');
    h3.className = 'profile-title';
    h3.textContent = profile.title;
    h3.setAttribute('title', profile.title);

    const dot = span(isVanillaLocal ? 'status-dot installed' : 'status-dot');
    dot.id = `status-dot-${id}`;
    dot.title = isVanillaLocal ? 'Instalado (Local)' : 'Comprobando...';

    row.append(h3, dot);
    return row;
}

function buildBadges(profile, isVanillaLocal) {
    const badges = document.createElement('div');
    badges.className = 'profile-badges';
    const versionBadge = span('badge version', profile.mc_version);
    versionBadge.setAttribute('title', profile.mc_version);
    badges.append(
        span('badge loader', `${profile.loader_name}${isVanillaLocal ? ' (PC)' : ''}`),
        versionBadge
    );
    return badges;
}

function buildProgress(id) {
    const progress = document.createElement('div');
    progress.className = 'card-progress hidden';
    progress.id = `card-progress-${id}`;

    const progressBar = document.createElement('div');
    progressBar.className = 'card-progress-bar';
    const progressFill = document.createElement('div');
    progressFill.className = 'card-progress-fill';
    progressFill.id = `card-progress-fill-${id}`;
    progressBar.appendChild(progressFill);

    const label = span('card-progress-label', 'Preparando...');
    label.id = `card-progress-label-${id}`;

    progress.append(progressBar, label);
    return progress;
}

function buildDropdownMenu(id, isVanillaLocal) {
    const menu = document.createElement('div');
    menu.className = 'card-dropdown-menu hidden';
    menu.id = `dropdown-menu-${id}`;

    if (!isVanillaLocal) {
        menu.append(
            menuButton('open-folder', 'folder-open', 'Abrir Carpeta'),
            menuButton('view-mods', 'puzzle', 'Ver Mods'),
            menuButton('reinstall', 'refresh-cw', 'Reinstalar')
        );
        const hr = document.createElement('hr');
        hr.style.cssText = 'border: 0; border-top: 1px solid rgba(255,255,255,0.1); margin: 4px 0;';
        menu.append(hr, menuButton('delete', 'trash', 'Eliminar Instancia', DANGER_COLOR));
    } else {
        menu.appendChild(menuButton('delete-local', 'trash', 'Eliminar de .minecraft', DANGER_COLOR));
    }
    return menu;
}

function buildActions(id, isVanillaLocal) {
    const actions = document.createElement('div');
    actions.className = 'profile-actions';
    const playGroup = document.createElement('div');
    playGroup.className = 'play-button-group';

    const playBtn = document.createElement('button');
    playBtn.className = 'play-btn-card';
    playBtn.id = `play-btn-${id}`;
    playBtn.dataset.action = 'play';
    playBtn.textContent = 'Jugar';

    const dropdownToggle = document.createElement('button');
    dropdownToggle.className = 'play-dropdown-toggle';
    dropdownToggle.id = `dropdown-toggle-${id}`;
    dropdownToggle.dataset.action = 'toggle-menu';
    dropdownToggle.setAttribute('aria-label', 'Más opciones');
    dropdownToggle.title = 'Más opciones';
    dropdownToggle.appendChild(icon('ellipsis-vertical'));

    const menu = buildDropdownMenu(id, isVanillaLocal);
    menu._originalParent = playGroup;

    playGroup.append(playBtn, dropdownToggle, menu);
    actions.appendChild(playGroup);
    return { actions, menu };
}

// Acciones compartidas por el menú desplegable (que se mueve al <body> al abrirse)
// y por la propia tarjeta. Devuelve true si la acción estaba manejada.
async function runCardAction(action, { id, profile }) {
    switch (action) {
        case 'open-folder':
            closeAllDropdowns();
            document.dispatchEvent(new CustomEvent('lumineria:open-folder', { detail: { id } }));
            return true;
        case 'view-mods':
            closeAllDropdowns();
            document.dispatchEvent(new CustomEvent('lumineria:open-mods', { detail: { id } }));
            return true;
        case 'reinstall': {
            closeAllDropdowns();
            const confirmado = await showConfirm(`¿Reinstalar "${profile.title}"? Se reinstalará el cargador y las librerías.`);
            if (confirmado) {
                document.dispatchEvent(new CustomEvent('lumineria:play-profile', {
                    detail: { id, force: true, isLocal: false, localProfile: null }
                }));
            }
            return true;
        }
        case 'delete': {
            closeAllDropdowns();
            const confirmado = await showConfirm(
                `¿Eliminar "${profile.title}" permanentemente? Se borrará la carpeta de la instancia y no se podrá deshacer.`
            );
            if (confirmado) {
                try {
                    await deleteProfileFromDisk(id);
                    updateStatus(`Instancia "${profile.title}" eliminada.`);
                    drawProfiles();
                } catch (e) {
                    await showAlert("Error al eliminar: " + e);
                }
            }
            return true;
        }
        case 'delete-local': {
            closeAllDropdowns();
            const confirmado = await showConfirm(
                `¿Eliminar "${profile.title}" de tu carpeta .minecraft real? Esto borra la versión instalada directamente de tu instalación de Minecraft.`
            );
            if (confirmado) {
                try {
                    await invoke('delete_vanilla_version', { versionId: id });
                    updateStatus(`"${profile.title}" eliminado de .minecraft.`);
                    drawProfiles();
                } catch (e) {
                    await showAlert("Error al eliminar: " + e);
                }
            }
            return true;
        }
        default:
            return false;
    }
}

export function renderCard(id, profile, isVanillaLocal, sig) {
    const ctx = { id, profile };

    const card = document.createElement('div');
    card.className = 'profile-card';
    if (isVanillaLocal) card.classList.add('local-pc-card');
    card.id = `card-${id}`;
    card.dataset.profileId = id;
    card._sig = sig;

    const bg = document.createElement('div');
    bg.className = 'profile-card-bg';
    bg.appendChild(createSafeImage(profile.image ? profile.image : 'assets/logo.png', { className: 'profile-card-img' }));

    const { actions, menu } = buildActions(id, isVanillaLocal);
    menu.addEventListener('click', (event) => {
        const btn = event.target.closest('button');
        if (btn) runCardAction(btn.dataset.action, ctx);
    });

    const content = document.createElement('div');
    content.className = 'profile-content';
    content.append(buildTitleRow(id, profile, isVanillaLocal), buildBadges(profile, isVanillaLocal), buildProgress(id), actions);
    card.append(bg, content);

    card.addEventListener('click', async (event) => {
        const btn = event.target.closest('button');
        const action = btn ? btn.dataset.action : null;

        if (btn) event.stopPropagation();

        if (action === 'toggle-menu') {
            toggleCardDropdown(id);
            return;
        }
        if (action === 'play') {
            closeAllDropdowns();
            document.dispatchEvent(new CustomEvent('lumineria:play-profile', {
                detail: { id, isLocal: isVanillaLocal, localProfile: isVanillaLocal ? profile : null }
            }));
            return;
        }
        if (action === 'kill') {
            invoke('kill_instance', { profileId: id });
            return;
        }
        if (action === 'cancel-prep') {
            btn.innerText = 'Cancelando...';
            btn.disabled = true;
            document.dispatchEvent(new CustomEvent('lumineria:cancel-preparation', { detail: { id } }));
            return;
        }
        if (await runCardAction(action, ctx)) return;

        closeAllDropdowns();
        document.dispatchEvent(new CustomEvent('lumineria:open-instance-detail', {
            detail: { id, isLocal: isVanillaLocal, localProfile: isVanillaLocal ? profile : null }
        }));
    });

    return card;
}

function toggleCardDropdown(id) {
    const menu = document.getElementById(`dropdown-menu-${id}`);
    const toggleBtn = document.getElementById(`dropdown-toggle-${id}`);
    if (!menu || !toggleBtn) return;

    const isOpen = !menu.classList.contains('hidden');
    closeAllDropdowns();
    if (isOpen) return;

    document.body.appendChild(menu);
    menu.classList.remove('hidden');
    positionDropdown(menu, toggleBtn);
}

function positionDropdown(menu, anchorEl) {
    menu.style.position = 'fixed';
    menu.style.zIndex = '9999';
    menu.style.visibility = 'hidden';
    menu.style.top = '0px';
    menu.style.left = '0px';
    menu.style.right = 'auto';
    menu.style.bottom = 'auto';

    const anchorRect = anchorEl.getBoundingClientRect();
    const menuRect = menu.getBoundingClientRect();
    const margin = 6;

    let top = anchorRect.bottom + margin;
    if (top + menuRect.height > window.innerHeight - margin) {
        top = anchorRect.top - menuRect.height - margin;
        if (top < margin) top = margin;
    }

    let left = anchorRect.right - menuRect.width;
    if (left < margin) left = margin;
    if (left + menuRect.width > window.innerWidth - margin) {
        left = window.innerWidth - menuRect.width - margin;
    }

    menu.style.top = `${top}px`;
    menu.style.left = `${left}px`;
    menu.style.visibility = 'visible';
}

export function closeAllDropdowns() {
    document.querySelectorAll('.card-dropdown-menu').forEach(menu => {
        menu.classList.add('hidden');
        if (menu._originalParent && menu.parentElement !== menu._originalParent) {
            menu._originalParent.appendChild(menu);
        }
    });
}
document.addEventListener('click', (e) => {
    if (!e.target.closest('.card-dropdown-menu') && !e.target.closest('[data-action="toggle-menu"]')) {
        closeAllDropdowns();
    }
});
document.addEventListener('scroll', closeAllDropdowns, true);

async function refreshAllCardStatuses(profileKeys) {
    for (const id of profileKeys) {
        refreshCardStatus(id);
    }
}

export async function refreshCardStatus(id) {
    try {
        const dot = document.getElementById(`status-dot-${id}`);
        const playBtn = document.getElementById(`play-btn-${id}`);
        const card = document.getElementById(`card-${id}`);
        const isLocal = card && card.classList.contains('local-pc-card');

        if (isLocal) {
            if (dot) {
                dot.classList.add('installed');
                dot.title = 'Instalado (Local)';
            }
            if (playBtn && !isInstanceRunning(id)) {
                playBtn.innerText = 'Jugar';
            }
            return;
        }
        const status = await getInstanceStatus(id);

        if (dot) {
            dot.classList.toggle('installed', status.installed);
            dot.title = status.installed ? 'Instalado y listo' : 'No instalado';
        }
        if (playBtn && !isInstanceRunning(id)) {
            playBtn.innerText = status.installed ? 'Jugar' : 'Instalar';
        }
    } catch (e) {
        console.warn(`No se pudo comprobar el estado de ${id}:`, e);
    }
}

export function setCardPlayState(id, disabled) {
    const playBtn = document.getElementById('play-btn-' + id);
    if (playBtn) playBtn.disabled = disabled;
}

export function updateCardProgress(id, percent, label) {
    if (percent <= 0) {
        cardProgressState.delete(id);
    } else {
        cardProgressState.set(id, { percent, label });
    }
    document.dispatchEvent(new CustomEvent('lumineria:card-progress', { detail: { id, percent, label } }));
    applyCardProgressDOM(id);
}

function applyCardProgressDOM(id) {
    const container = document.getElementById(`card-progress-${id}`);
    const fill = document.getElementById(`card-progress-fill-${id}`);
    const labelEl = document.getElementById(`card-progress-label-${id}`);
    if (!container || !fill) return;

    const state = cardProgressState.get(id);
    if (!state) {
        container.classList.add('hidden');
        fill.style.width = '0%';
        return;
    }

    container.classList.remove('hidden');
    fill.style.width = `${state.percent}%`;
    if (labelEl && state.label) labelEl.innerText = state.label;

    if (state.percent >= 100) {
        setTimeout(() => {
            container.classList.add('hidden');
            cardProgressState.delete(id);
        }, 1500);
    }
}

export async function initSettingsPanel() {
    await loadSettings();
    const ramMinInput = document.getElementById('ram-min-input');
    const ramMaxInput = document.getElementById('ram-max-input');
    const javaArgsInput = document.getElementById('java-args-input');
    const saveBtn = document.getElementById('settings-save-btn');

    if (!ramMinInput || !ramMaxInput) return;

    ramMinInput.value = getSettings().ramMinMb;
    ramMaxInput.value = getSettings().ramMaxMb;
    if (javaArgsInput) javaArgsInput.value = getSettings().javaArgsExtra || "";

    saveBtn?.addEventListener('click', async () => {
        const min = parseInt(ramMinInput.value);
        const max = parseInt(ramMaxInput.value);

        if (min > max) return showAlert("La RAM mínima no puede ser mayor a la máxima.");

        await saveSettings({
            ramMinMb: min,
            ramMaxMb: max,
            javaArgsExtra: javaArgsInput.value
        });
        updateStatus("Ajustes guardados correctamente.");
    });

    initGpuStatusPanel();
}

async function initGpuStatusPanel() {
    const dot = document.getElementById('gpu-status-dot');
    const label = document.getElementById('gpu-status-label');
    const forceCheckbox = document.getElementById('force-shaders-checkbox');
    if (!dot || !label || !forceCheckbox) return;

    forceCheckbox.checked = !!getSettings().forceShaders;
    await renderGpuInfo(dot, label);

    forceCheckbox.addEventListener('change', async () => {
        await saveSettings({ forceShaders: forceCheckbox.checked });
        updateStatus(forceCheckbox.checked
            ? "Shaders forzados. Se aplica desde la próxima sincronización de cada instancia."
            : "Se vuelve a respetar la detección automática de GPU.");
        renderGpuInfo(dot, label);
    });
}

async function renderGpuInfo(dot, label) {
    try {
        const info = await invoke('get_gpu_info');
        const forced = !!getSettings().forceShaders;

        const tierMeta = {
            discrete: { desc: 'los shaders se activan con normalidad.', ok: true },
            integrated: { desc: 'los shaders se desactivan automáticamente en los modpacks que los traen.', ok: false },
            none: { desc: 'no se pudo confirmar si es apta, los shaders quedan desactivados por seguridad.', ok: false }
        }[info.tier] ?? { desc: 'estado desconocido.', ok: false };

        dot.classList.toggle('installed', tierMeta.ok || forced);

        let text = `${info.name} — ${tierMeta.desc}`;
        if (forced && !tierMeta.ok) text += ' (forzado a activo por vos)';
        label.textContent = text;
    } catch (e) {
        label.textContent = 'No se pudo consultar el estado de la GPU.';
        console.warn('get_gpu_info falló:', e);
    }
}

export function setCardPreparing(id, isPreparing) {
    const playBtn = document.getElementById(`play-btn-${id}`);
    if (!playBtn) return;

    if (isPreparing) {
        playBtn.innerText = 'Cancelar';
        playBtn.classList.add('btn-kill');
        playBtn.dataset.action = 'cancel-prep';
        playBtn.disabled = false;
    } else if (isInstanceRunning(id)) {
        playBtn.innerText = 'Detener';
        playBtn.classList.add('btn-kill');
        playBtn.dataset.action = 'kill';
        playBtn.disabled = false;
    } else {
        playBtn.innerText = 'Jugar';
        playBtn.classList.remove('btn-kill');
        playBtn.dataset.action = 'play';
        playBtn.disabled = false;
    }
}