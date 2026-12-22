import { invoke } from '../core/tauri.js';
import { STATE } from '../core/state.js';
import { runtimesStore } from '../core/appState.js';
import { invoke_ws_action } from './actions.js';
import { updateStatus } from '../ui/status.js';
import { setOptions } from '../utils/dom.js';
import { toastWarning, toastError } from '../ui/toast.js';
import { withGuard } from '../ui/guard.js';

export function mcVersionToNeoforgePrefix(mcVersion) {
    const parts = mcVersion.split('.');
    if (parts[0] === '1') {
        if (parts.length >= 3) return `${parts[1]}.${parts[2]}`;
        return `${parts[1]}.0`;
    }
    if (parts.length >= 3) return `${parts[0]}.${parts[1]}.${parts[2]}`;
    return `${parts[0]}.${parts[1]}.0`;
}

export async function getLatestLoaderVersion(type, mcVersion) {
    if (type === 'fabric') {
        const res = await fetch(`https://meta.fabricmc.net/v2/versions/loader/${mcVersion}`);
        const loaders = await res.json();
        const stable = loaders.find(l => l.loader.stable) || loaders[0];
        return stable ? stable.loader.version : null;
    }
    if (type === 'neoforge') {
        if (STATE.cachedNeoForge.length === 0) STATE.cachedNeoForge = await invoke('fetch_neoforge_versions');
        const prefix = mcVersionToNeoforgePrefix(mcVersion);
        const matches = STATE.cachedNeoForge.filter(v => v.startsWith(`${prefix}.`));
        return matches.length ? matches[0] : null;
    }
    if (type === 'forge') {
        if (Object.keys(STATE.cachedForge).length === 0) STATE.cachedForge = await invoke('fetch_forge_versions');
        const matches = STATE.cachedForge[mcVersion] || [];
        return matches.length ? matches[matches.length - 1] : null;
    }
    return null;
}

async function ensureMojangVersions() {
    if (STATE.mojangVersionsCache.length === 0) {
        try {
            const res = await fetch("https://piston-meta.mojang.com/mc/game/version_manifest_v2.json");
            const data = await res.json();
            STATE.mojangVersionsCache = data.versions
                .filter(v => v.type === "release")
                .map(v => v.id);
        } catch (e) {
            STATE.mojangVersionsCache = ['1.21.1', '1.20.1', '1.19.2', '1.18.2', '1.16.5'];
        }
    }
}

async function ensureLoaderCacheForType(type) {
    if (type === 'forge' && Object.keys(STATE.cachedForge).length === 0) {
        try { STATE.cachedForge = await invoke('fetch_forge_versions'); } catch (e) { }
    }
    if (type === 'neoforge' && STATE.cachedNeoForge.length === 0) {
        try { STATE.cachedNeoForge = await invoke('fetch_neoforge_versions'); } catch (e) { }
    }
}

function isMcVersionSupported(type, mcVersion) {
    if (type === 'paper' || type === 'velocity' || type === 'fabric') return true;
    if (type === 'forge') return !!(STATE.cachedForge[mcVersion]?.length);
    if (type === 'neoforge') {
        if (STATE.cachedNeoForge.length === 0) return true;
        const prefix = mcVersionToNeoforgePrefix(mcVersion);
        return STATE.cachedNeoForge.some(v => v.startsWith(`${prefix}.`));
    }
    return true;
}

export async function updateVersions() {
    const type = document.getElementById('new-type').value;
    const versionSelect = document.getElementById('new-version');
    const versionLbl = document.getElementById('version-lbl');
    if (!versionSelect || !versionLbl) return;

    const PAPER_PROJECTS = ['paper', 'velocity', 'folia'];

    if (PAPER_PROJECTS.includes(type)) {
        versionLbl.innerText = type === 'velocity' ? 'Versión de Velocity' : 'Versión de Minecraft';
        versionSelect.innerHTML = "<option>Cargando versiones...</option>";
        try {
            if (!STATE.cachedProjectVersions[type]) {
                STATE.cachedProjectVersions[type] = await invoke('fetch_paper_project_versions', { project: type });
            }
            const versions = STATE.cachedProjectVersions[type].slice().reverse();
            setOptions(versionSelect, versions);
        } catch (e) {
            setOptions(versionSelect, [{ value: '', label: 'No se pudieron cargar las versiones' }]);
            toastError(e, 'No se pudieron cargar las versiones');
        }
    } else {
        versionLbl.innerText = 'Versión de Minecraft';
        versionSelect.innerHTML = "<option>Cargando lista inteligente...</option>";
        await ensureMojangVersions();
        await ensureLoaderCacheForType(type);
        const filteredVersions = STATE.mojangVersionsCache.filter(v => isMcVersionSupported(type, v));
        setOptions(versionSelect, filteredVersions);
    }
}

export async function updateLoaders() {
    const type = document.getElementById('new-type').value;
    const version = document.getElementById('new-version').value;
    const loaderSelect = document.getElementById('new-loader');
    const loaderField = document.getElementById('loader-field');

    if (type === 'paper' || type === 'velocity' || type === 'folia') {
        loaderField.style.display = 'none';
        return;
    }
    loaderField.style.display = '';
    loaderSelect.innerHTML = "<option>Cargando loaders...</option>";

    if (type === 'fabric') {
        try {
            const res = await fetch(`https://meta.fabricmc.net/v2/versions/loader/${version}`);
            const loaders = await res.json();
            setOptions(loaderSelect, loaders.map(l => l.loader.version));
        } catch (e) {
            loaderSelect.innerHTML = "<option value='0.15.11'>0.15.11 (Default)</option>";
        }
    } else if (type === 'neoforge') {
        if (STATE.cachedNeoForge.length === 0) STATE.cachedNeoForge = await invoke('fetch_neoforge_versions');
        const prefix = mcVersionToNeoforgePrefix(version);
        const matches = STATE.cachedNeoForge.filter(v => v.startsWith(`${prefix}.`));
        setOptions(loaderSelect, matches);
    } else if (type === 'forge') {
        if (Object.keys(STATE.cachedForge).length === 0) STATE.cachedForge = await invoke('fetch_forge_versions');
        const matches = (STATE.cachedForge[version] || []).slice().reverse();
        setOptions(loaderSelect, matches.map(v => ({
            value: v,
            label: v.startsWith(`${version}-`) ? v.slice(version.length + 1) : v,
        })));
    }
}

// Por defecto, contenedor si el agente tiene podman/docker y Java directo si no.
function selectDefaultRuntime() {
    const select = document.getElementById('new-runtime');
    // Un agente antiguo no informa de sus runtimes: solo sabe de contenedores.
    const legacy = runtimesStore.get().length === 0;
    const hasContainers = legacy || runtimesStore.get().some(r => r === 'podman' || r === 'docker');
    const hasProcess = runtimesStore.get().includes('process');
    select.querySelector('option[value="container"]').disabled = !hasContainers;
    select.querySelector('option[value="process"]').disabled = !hasProcess;
    select.value = hasContainers || !hasProcess ? 'container' : 'process';
    refreshRuntimeAvailability();
}

let sourcePack = null;
let addingServer = false;
let creatingPack = false;
const MOD_TYPES = ['neoforge', 'forge', 'fabric'];
const RUNTIME_LABELS = { container: 'Contenedor', process: 'Java directo', pack_only: 'Solo pack' };

// Refleja el valor de un <select> oculto en sus tarjetas (activa / deshabilitada).
function syncTiles(containerId, select) {
    document.querySelectorAll(`#${containerId} .tile`).forEach(tile => {
        const opt = select.querySelector(`option[value="${tile.dataset.value}"]`);
        tile.disabled = !!opt?.disabled;
        const active = select.value === tile.dataset.value;
        tile.classList.toggle('active', active);
        tile.setAttribute('aria-pressed', String(active));
    });
}

// "Solo pack" únicamente tiene sentido con un cargador de mods.
function refreshRuntimeAvailability() {
    const type = document.getElementById('new-type').value;
    const runtime = document.getElementById('new-runtime');
    const packOpt = runtime.querySelector('option[value="pack_only"]');
    packOpt.disabled = !!sourcePack || !MOD_TYPES.includes(type);
    if (packOpt.disabled && runtime.value === 'pack_only') {
        const first = [...runtime.options].find(o => !o.disabled);
        if (first) runtime.value = first.value;
    }
    syncTiles('runtime-tiles', runtime);
    document.getElementById('resources-section').style.display = runtime.value === 'pack_only' ? 'none' : '';
    updateSummary();
}

function slugify(name) {
    return name.toLowerCase().replace(/[^a-z0-9]/g, '-').replace(/^-+|-+$/g, '');
}

function updateSummary() {
    const val = id => document.getElementById(id).value;
    const typeOpt = document.getElementById('new-type').selectedOptions[0];
    const loader = document.getElementById('loader-field').style.display === 'none' ? '' : val('new-loader');
    const chips = [typeOpt?.textContent, val('new-version'), loader, RUNTIME_LABELS[val('new-runtime')]]
        .filter(Boolean);
    if (val('new-runtime') !== 'pack_only') chips.push(`:${val('new-port')}`, `${val('new-min-ram')}–${val('new-max-ram')}`);
    const box = document.getElementById('creator-summary');
    box.replaceChildren(...chips.map(text => {
        const chip = document.createElement('span');
        chip.className = 'chip';
        chip.textContent = text;
        return chip;
    }));
}

export async function submitCreateServer() {
    const name = document.getElementById('new-name').value.trim();
    const type = document.getElementById('new-type').value;
    const version = document.getElementById('new-version').value;
    const loader = document.getElementById('new-loader').value;
    const port = parseInt(document.getElementById('new-port').value);
    const minRam = document.getElementById('new-min-ram').value;
    const maxRam = document.getElementById('new-max-ram').value;
    const onlineMode = document.getElementById('new-online-mode').checked;
    const runtime = document.getElementById('new-runtime').value;

    if (runtime === 'pack_only' && !['neoforge', 'forge', 'fabric'].includes(type)) {
        return void toastWarning("Un pack solo admite Forge, NeoForge o Fabric.");
    }
    if (!name) return void toastWarning("Escribí un nombre para el proyecto.");
    if (!version || !/^\d/.test(version) || (MOD_TYPES.includes(type) && !/^\d/.test(loader))) return toastWarning('Elegí una versión y un cargador disponibles.');
    if (creatingPack && runtime !== 'pack_only') return toastWarning('Elegí un cargador de mods.');

    // El agent rechaza ids que empiezan por '-', así que se recortan los guiones de los extremos.
    const server_id = addingServer ? sourcePack.id : slugify(name);
    if (!server_id) return void toastWarning("El nombre debe contener al menos una letra o número.");
    const config = {
        source_pack: sourcePack?.id || null,
        display_name: name,
        server_type: type,
        mc_version: version,
        loader_version: (type !== 'paper' && type !== 'velocity' && type !== 'folia') ? loader : null,
        port: runtime === 'pack_only' ? 0 : port,
        min_ram: minRam,
        max_ram: maxRam,
        online_mode: onlineMode,
        enforce_secure_profile: onlineMode,
        runtime,
    };

    document.getElementById('creator-modal').classList.add('hidden');
    updateStatus(runtime === 'pack_only' ? 'Creando modpack…' : 'Instalando servidor en segundo plano…', "#fab387");
    if (addingServer) {
        await invoke('change_project_mode', { id: server_id, mode: 'both', config });
        return;
    }
    await invoke_ws_action({ type: "create_server", id: server_id, config: config });
}

export function initCreator() {
    const refreshChoices = async () => {
        try {
            await updateVersions();
            await updateLoaders();
        } catch (e) {
            toastError(e, 'No se pudieron cargar las versiones disponibles');
        }
    };

    const typeSelect = document.getElementById('new-type');
    const openCreator = async (pack = false, source = null, attach = false) => {
        addingServer = attach;
        sourcePack = source;
        creatingPack = pack;
        const byId = id => document.getElementById(id);
        byId('creator-title').textContent = pack ? 'Crear modpack' : source ? 'Crear servidor desde ' + source.display_name : 'Crear servidor';
        byId('btn-submit-create').textContent = pack ? 'Guardar modpack' : 'Crear e instalar';
        byId('new-name').readOnly = attach;
        byId('new-name').value = attach ? source.display_name : source ? source.id + '-servidor' : '';
        byId('new-name').dispatchEvent(new Event('input'));
        byId('new-online-mode').checked = true;
        document.querySelector('.creator-sub').textContent = pack ? 'Guardá el proyecto y añadí mods sin instalar un servidor.' : source ? 'Se copiará esta versión. Los cambios posteriores del pack no modificarán el servidor.' : 'Elegí el motor, la versión y cómo se ejecuta.';
        if (attach) {
            byId('creator-title').textContent = 'Añadir servidor';
            byId('btn-submit-create').textContent = 'Instalar en esta instancia';
            document.querySelector('.creator-sub').textContent = 'Se conservarán el modpack y su identificador. Revisá la memoria y el puerto.';
        }
        byId('runtime-tiles').querySelector('[data-value="pack_only"]').hidden = Boolean(source);
        byId('runtime-tiles').closest('section').hidden = pack;
        byId('new-name').placeholder = source ? 'Nombre del servidor' : pack ? 'Mi modpack' : 'Mi servidor';
        byId('type-tiles').closest('section').hidden = !!source;
        byId('new-version').closest('section').hidden = !!source;
        for (const tile of byId('type-tiles').querySelectorAll('.tile')) {
            tile.hidden = pack && !MOD_TYPES.includes(tile.dataset.value);
        }
        if (source) typeSelect.value = source.server_type;
        else if (pack) typeSelect.value = 'fabric';
        selectDefaultRuntime();
        if (pack) byId('new-runtime').value = 'pack_only';
        refreshRuntimeAvailability();
        syncTiles('type-tiles', typeSelect);
        document.getElementById('creator-modal').classList.remove('hidden');
        document.getElementById('new-name').focus();
        if (source) {
            setOptions(byId('new-version'), [source.mc_version]);
            setOptions(byId('new-loader'), [source.engine_build]);
        } else await refreshChoices();
        updateSummary();
    };
    document.getElementById('project-mode').addEventListener('attach-server', event => openCreator(false, event.detail, true));
    document.getElementById('btn-new-server').onclick = () => openCreator();
    document.getElementById('btn-new-pack').onclick = () => openCreator(true);
    document.getElementById('pack-create-server').onclick = () => {
        const source = document.getElementById('pack-create-server').pack;
        if (source?.pack_only && source.engine_build) openCreator(false, source);
    };

    // Escape cierra el creador; Enter en el nombre lo envía
    document.getElementById('creator-modal').addEventListener('keydown', (e) => {
        if (e.key === 'Escape') document.getElementById('creator-modal').classList.add('hidden');
        else if (e.key === 'Enter' && e.target.id === 'new-name') document.getElementById('btn-submit-create').click();
    });


    document.getElementById('btn-cancel-create').onclick = () => {
        document.getElementById('creator-modal').classList.add('hidden');
    };

    const runtimeSelect = document.getElementById('new-runtime');
    const bindTiles = (containerId, select) => {
        document.querySelectorAll(`#${containerId} .tile`).forEach(tile => {
            tile.onclick = () => {
                if (tile.disabled) return;
                select.value = tile.dataset.value;
                select.dispatchEvent(new Event('change'));
            };
        });
    };
    bindTiles('type-tiles', typeSelect);
    bindTiles('runtime-tiles', runtimeSelect);

    typeSelect.onchange = async () => {
        syncTiles('type-tiles', typeSelect);
        refreshRuntimeAvailability();
        await refreshChoices();
        updateSummary();
    };
    runtimeSelect.onchange = refreshRuntimeAvailability;

    document.getElementById('new-version').onchange = () => updateLoaders()
        .then(updateSummary)
        .catch(e => toastError(e, 'No se pudieron cargar los cargadores'));
    document.getElementById('new-loader').addEventListener('change', updateSummary);
    ['new-port', 'new-min-ram', 'new-max-ram'].forEach(id =>
        document.getElementById(id).addEventListener('input', updateSummary));
    document.getElementById('new-name').addEventListener('input', (e) => {
        document.getElementById('new-id-preview').textContent = slugify(e.target.value) || '—';
    });
    withGuard(document.getElementById('btn-submit-create'), submitCreateServer, 'Creando...');
}