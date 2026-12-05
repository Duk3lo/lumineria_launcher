import { listMods, toggleMod } from '../../core/state.js';
import { refreshCardStatus } from '../../ui/ui.js';
import { createEl, setMessage } from '../../core/domSafety.js';
import { icon } from '../../core/icons.js';

const modsListEl = document.getElementById('mods-list');
const modsCountLabel = document.getElementById('mods-count-label');
const modsSearchInput = document.getElementById('mods-search-input');

let currentProfileId = null;
let currentMods = [];

export async function renderModsForInstance(profileId) {
    currentProfileId = profileId;
    setMessage(modsListEl, 'mods-empty-state', 'Cargando mods...');
    modsSearchInput.value = '';

    try {
        currentMods = await listMods(profileId);
        renderModsList(currentMods);
    } catch (e) {
        setMessage(modsListEl, 'mods-empty-state', `Error al leer la carpeta de mods: ${e}`);
        console.error(e);
    }
}

function renderModsList(mods) {
    const activeCount = mods.filter(m => m.enabled).length;
    modsCountLabel.innerText = `${activeCount} / ${mods.length} activos`;

    if (mods.length === 0) {
        setMessage(modsListEl, 'mods-empty-state', 'Esta instancia todavía no tiene mods instalados. Jugala una vez para sincronizarlos.');
        return;
    }

    modsListEl.replaceChildren();
    mods.forEach(mod => {
        const row = document.createElement('div');
        row.className = `mod-row ${mod.enabled ? '' : 'disabled-row'}`;
        row.id = `mod-row-${sanitizeId(mod.filename)}`;

        const checkbox = createEl('input', {
            attrs: { type: 'checkbox', 'aria-label': `Activar ${mod.displayName}` },
        });
        checkbox.checked = !!mod.enabled;
        checkbox.dataset.filename = mod.filename;

        row.append(
            createEl('div', { className: 'mod-icon' }, [icon('puzzle')]),
            createEl('div', { className: 'mod-info' }, [
                createEl('span', { className: 'mod-name', text: mod.displayName }),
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
    const query = modsSearchInput.value.trim().toLowerCase();
    const filtered = query
        ? currentMods.filter(m => m.displayName.toLowerCase().includes(query))
        : currentMods;
    renderModsList(filtered);
});

document.addEventListener('lumineria:mods-updated', (e) => {
    if (e.detail.id === currentProfileId) {
        renderModsForInstance(currentProfileId);
    }
});