import { placeholders } from '../../ui/loading.js';
import { getProfiles, listMods, toggleMod } from '../../core/state.js';
import { refreshCardStatus } from '../../ui/ui.js';
import { createEl, setMessage } from '../../core/domSafety.js';
import { icon } from '../../core/icons.js';
import { getPackMods, modIcon, prettyName } from '../play/packMods.js';
import { sincronizarModpack, isSyncing } from './launcher.js';
import { setModBrowserInstance, ensureBrowseLoaded } from './modBrowser.js';

const modsListEl = document.getElementById('mods-list');
const modsCountLabel = document.getElementById('mods-count-label');
const modsSearchInput = document.getElementById('mods-search-input');
const modsSubtabs = document.querySelectorAll('.mods-subtab');
const modsPanels = {
    installed: document.getElementById('mods-panel-installed'),
    discover: document.getElementById('mods-panel-discover'),
};
const modsDiscoverTab = document.getElementById('mods-subtab-discover');
const modsPublishedNote = document.getElementById('mods-published-note');

let currentProfileId = null;
let currentMods = [];
let activeSubtab = 'installed';
let packMeta = new Map(); // nombre de jar (minúsculas) → datos del pack (nombre, icono)
let pendingMods = []; // mods del pack que aún no están en la carpeta

/** Solo las instancias propias (no publicadas y con loader distinto de Vanilla) admiten mods extra. */
function isOwnInstance(profile) {
    if (!profile || profile.is_official === true) return false;
    const loader = String(profile.loader_name || '').trim().toLowerCase();
    return loader !== '' && loader !== 'vanilla';
}

function showSubtab(name) {
    if (name === 'discover' && modsDiscoverTab.classList.contains('hidden')) name = 'installed';
    activeSubtab = name;
    modsSubtabs.forEach(btn => {
        const active = btn.dataset.modsSubtab === name;
        btn.classList.toggle('active', active);
        btn.setAttribute('aria-selected', String(active));
    });
    for (const [key, panel] of Object.entries(modsPanels)) {
        panel.classList.toggle('hidden', key !== name);
    }
    if (name === 'discover') ensureBrowseLoaded();
}

function configureSubtabs(profile, own, profileChanged) {
    modsDiscoverTab.classList.toggle('hidden', !own);
    modsPublishedNote.classList.toggle('hidden', profile?.is_official !== true);
    if (profileChanged || !own) {
        showSubtab('installed');
    } else {
        showSubtab(activeSubtab);
    }
}

export async function renderModsForInstance(profileId) {
    const profileChanged = currentProfileId !== profileId;
    currentProfileId = profileId;
    const profile = getProfiles()[profileId];
    const own = isOwnInstance(profile);
    configureSubtabs(profile, own, profileChanged);

    if (profileChanged || !modsListEl.childElementCount) modsListEl.replaceChildren(...placeholders(5));
    modsSearchInput.value = '';

    try {
        const mods = await listMods(profileId);
        if (profileId !== currentProfileId) return; // cambió de instancia mientras cargaba
        currentMods = mods;
        packMeta = new Map();
        pendingMods = [];
        renderModsList(currentMods);
        loadPackMeta(profileId, profile?.packwiz_url);
    } catch (e) {
        if (profileId !== currentProfileId) return;
        setMessage(modsListEl, 'mods-empty-state', `Error al leer la carpeta de mods: ${e}`);
        console.error(e);
    }

    await setModBrowserInstance({
        profileId,
        mcVersion: profile?.mc_version,
        loaderName: profile?.loader_name,
        own,
        onChanged: reloadInstalledMods,
    });
}

const jarKey = (filename) => String(filename || '').toLowerCase().replace(/\.disabled$/, '');

/** Añade imagen y nombre legible a los mods del pack y avisa de los que faltan por instalar. */
async function loadPackMeta(profileId, packUrl) {
    if (!packUrl) return;
    const packMods = (await getPackMods(packUrl)).filter(m => (m.kind || 'mod') === 'mod');
    if (profileId !== currentProfileId || packMods.length === 0) return;
    packMeta = new Map(packMods.filter(m => m.filename).map(m => [jarKey(m.filename), m]));
    const have = new Set(currentMods.map(m => jarKey(m.filename)));
    pendingMods = packMods.filter(m => m.filename && !have.has(jarKey(m.filename)));
    renderModsList(filteredMods());
}

/** Vuelve a leer la carpeta de mods conservando el filtro de búsqueda. */
async function reloadInstalledMods() {
    const profileId = currentProfileId;
    if (!profileId) return;
    try {
        const mods = await listMods(profileId);
        if (profileId !== currentProfileId) return;
        currentMods = mods;
        renderModsList(filteredMods());
        refreshCardStatus(profileId);
    } catch (e) {
        console.error('No se pudo releer la lista de mods:', e);
    }
}

function filteredMods() {
    const query = modsSearchInput.value.trim().toLowerCase();
    return query
        ? currentMods.filter(m => m.displayName.toLowerCase().includes(query))
        : currentMods;
}

modsSubtabs.forEach(btn => {
    btn.addEventListener('click', () => showSubtab(btn.dataset.modsSubtab));
});

function renderModsList(mods) {
    const activeCount = mods.filter(m => m.enabled).length;
    modsCountLabel.innerText = `${activeCount} / ${mods.length} activos`;

    if (mods.length === 0) {
        setMessage(modsListEl, 'mods-empty-state', 'Esta instancia todavía no tiene mods instalados. Jugala una vez para sincronizarlos.');
        return;
    }

    modsListEl.replaceChildren();
    if (pendingMods.length > 0 && !modsSearchInput.value.trim()) {
        const installBtn = createEl('button', { className: 'secondary-btn mods-pending-btn', text: 'Instalar ahora', attrs: { type: 'button' } });
        installBtn.disabled = isSyncing(currentProfileId);
        installBtn.addEventListener('click', async () => {
            installBtn.disabled = true;
            installBtn.textContent = 'Instalando…';
            try { await sincronizarModpack(currentProfileId, { silent: true }); } catch (e) { console.warn(e); installBtn.disabled = false; installBtn.textContent = 'Reintentar'; }
        });
        modsListEl.appendChild(createEl('div', { className: 'mods-pending-note' }, [
            createEl('span', { text: `Faltan ${pendingMods.length} por instalar.` }),
            installBtn,
        ]));
        pendingMods.forEach(meta => {
            modsListEl.appendChild(createEl('div', { className: 'mod-row pending-row' }, [
                createEl('div', { className: 'mod-icon' }, [modIcon(meta)]),
                createEl('div', { className: 'mod-info' }, [
                    createEl('span', { className: 'mod-name', text: prettyName(meta.name) }),
                    createEl('span', { className: 'mod-meta', text: 'Pendiente de instalar' }),
                ]),
            ]));
        });
    }
    mods.forEach(mod => {
        const meta = packMeta.get(jarKey(mod.filename));
        const shownName = meta ? prettyName(meta.name) : mod.displayName;
        const row = document.createElement('div');
        row.className = `mod-row ${mod.enabled ? '' : 'disabled-row'}`;
        row.id = `mod-row-${sanitizeId(mod.filename)}`;

        const checkbox = createEl('input', {
            attrs: { type: 'checkbox', 'aria-label': `Activar ${mod.displayName}` },
        });
        checkbox.checked = !!mod.enabled;
        checkbox.dataset.filename = mod.filename;

        row.append(
            createEl('div', { className: 'mod-icon' }, [meta ? modIcon(meta) : icon('puzzle')]),
            createEl('div', { className: 'mod-info' }, [
                createEl('span', { className: 'mod-name', text: shownName, attrs: { title: mod.filename } }),
                createEl('span', { className: 'mod-meta', text: `${mod.sizeKb} KB · ${mod.enabled ? 'Activo' : 'Desactivado'}` }),
            ]),
            createEl('label', { className: 'toggle-switch' }, [
                checkbox,
                createEl('span', { className: 'toggle-slider' }),
            ]),
        );

        checkbox.addEventListener('change', () => handleToggle(mod, checkbox));
        modsListEl.appendChild(row);
    });
}

async function handleToggle(mod, checkboxEl) {
    if (!currentProfileId) return;
    checkboxEl.disabled = true;

    try {
        const newFilename = await toggleMod(currentProfileId, mod.filename, checkboxEl.checked);
        mod.filename = newFilename;
        mod.enabled = checkboxEl.checked;

        const row = checkboxEl.closest('.mod-row');
        row.classList.toggle('disabled-row', !mod.enabled);
        row.querySelector('.mod-meta').innerText = `${mod.sizeKb} KB · ${mod.enabled ? 'Activo' : 'Desactivado'}`;
        checkboxEl.dataset.filename = newFilename;

        const activeCount = currentMods.filter(m => m.enabled).length;
        modsCountLabel.innerText = `${activeCount} / ${currentMods.length} activos`;

        refreshCardStatus(currentProfileId);
    } catch (e) {
        checkboxEl.checked = !checkboxEl.checked;
        console.error('No se pudo cambiar el estado del mod:', e);
    } finally {
        checkboxEl.disabled = false;
    }
}

function sanitizeId(filename) {
    return filename.replace(/[^a-zA-Z0-9]/g, '-');
}

modsSearchInput?.addEventListener('input', () => {
    renderModsList(filteredMods());
});

document.addEventListener('lumineria:mods-updated', (e) => {
    if (e.detail.id === currentProfileId) {
        renderModsForInstance(currentProfileId);
    }
});