import { getInstanceDir } from '../../core/state.js';
import { invoke } from '../../core/tauri.js';
import { createEl, setMessage } from '../../core/domSafety.js';
import { icon } from '../../core/icons.js';

const rpListEl = document.getElementById('rp-list');
const rpCountLabel = document.getElementById('rp-count-label');
const rpSearchInput = document.getElementById('rp-search-input');

let currentProfileId = null;
let currentRPs = [];

export async function renderResourcePacksForInstance(profileId) {
    currentProfileId = profileId;
    setMessage(rpListEl, 'mods-empty-state', 'Cargando paquetes de recursos...');
    rpSearchInput.value = '';

    try {
        const instanceDir = await getInstanceDir(profileId);
        currentRPs = await invoke('list_resource_packs', { instanceDir });
        renderRPList(currentRPs);
    } catch (e) {
        setMessage(rpListEl, 'mods-empty-state', `Error al leer resourcepacks: ${e}`);
    }
}

function renderRPList(rps) {
    const activeCount = rps.filter(r => r.enabled).length;
    rpCountLabel.innerText = `${activeCount} / ${rps.length} activos`;

    if (rps.length === 0) {
        setMessage(rpListEl, 'mods-empty-state', 'No hay paquetes de recursos instalados.');
        return;
    }

    rpListEl.replaceChildren();
    rps.forEach(rp => {
        const row = document.createElement('div');
        row.className = `mod-row ${rp.enabled ? '' : 'disabled-row'}`;
        const checkbox = createEl('input', {
            attrs: { type: 'checkbox', 'aria-label': `Activar ${rp.displayName}` },
        });
        checkbox.checked = !!rp.enabled;
        checkbox.dataset.filename = rp.filename;

        const icon = createEl('div', { className: 'mod-icon' }, [icon('palette')]);
        icon.style.background = 'linear-gradient(135deg, #10b981, #059669)';

        row.append(
            icon,
            createEl('div', { className: 'mod-info' }, [
                createEl('span', { className: 'mod-name', text: rp.displayName }),
                createEl('span', { className: 'mod-meta', text: `${rp.sizeKb} KB · ${rp.enabled ? 'Activo' : 'Desactivado'}` }),
            ]),
            createEl('label', { className: 'toggle-switch' }, [
                checkbox,
                createEl('span', { className: 'toggle-slider' }),
            ]),
        );

        checkbox.addEventListener('change', () => handleRPToggle(rp, checkbox));
        rpListEl.appendChild(row);
    });
}

async function handleRPToggle(rp, checkboxEl) {
    checkboxEl.disabled = true;
    try {
        const instanceDir = await getInstanceDir(currentProfileId);
        const newFilename = await invoke('toggle_resource_pack', { instanceDir, filename: rp.filename, enable: checkboxEl.checked });
        rp.filename = newFilename;
        rp.enabled = checkboxEl.checked;
        const row = checkboxEl.closest('.mod-row');
        row.classList.toggle('disabled-row', !rp.enabled);
        row.querySelector('.mod-meta').innerText = `${rp.sizeKb} KB · ${rp.enabled ? 'Activo' : 'Desactivado'}`;
        const activeCount = currentRPs.filter(r => r.enabled).length;
        rpCountLabel.innerText = `${activeCount} / ${currentRPs.length} activos`;
    } catch (e) {
        checkboxEl.checked = !checkboxEl.checked;
        console.error('No se pudo cambiar el estado del paquete de recursos:', e);
    } finally {
        checkboxEl.disabled = false;
    }
}

rpSearchInput?.addEventListener('input', () => {
    const query = rpSearchInput.value.trim().toLowerCase();
    const filtered = query ? currentRPs.filter(r => r.displayName.toLowerCase().includes(query)) : currentRPs;
    renderRPList(filtered);
});

document.addEventListener('lumineria:mods-updated', (e) => {
    if (e.detail.id === currentProfileId) {
        renderResourcePacksForInstance(currentProfileId);
    }
});