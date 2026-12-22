// Panel «Descubrir»: busca en Modrinth y añade al servidor abierto lo que admite su tipo.
import { invoke } from '../../core/tauri.js';
import { current, setOperationBusy } from '../../core/appState.js';
import { h } from '../../utils/dom.js';
import { icon, iconText } from '../../core/icons.js';
import { safeHttpsUrl } from '../../utils/safeUrl.js';
import { addMod, addDatapack, addVelocityPlugin, listVelocityPlugins, importModpack } from '../../features/actions.js';
import { showConfirm } from '../confirmModal.js';
import { toastError } from '../toast.js';
import { applyActionState } from './actionState.js';


const SEARCH_DEBOUNCE_MS = 350;
const ICON_HOSTS = ['cdn.modrinth.com'];
const toPack = (path, folder) => (serverId, { slug }) =>
    addMod(serverId, `https://modrinth.com/${path}/${encodeURIComponent(slug)}`, folder);
// Cada categoría: texto del selector, textos del botón y cómo se añade al servidor.
const KINDS = {
    mods: { label: 'Mods', add: toPack('mod', 'mods') },
    modpacks: { label: 'Modpacks' },
    shaders: { label: 'Shaders', add: toPack('shader', 'shaderpacks') },
    resourcepacks: { label: 'Resource packs', add: toPack('resourcepack', 'resourcepacks') },
    plugins: {
        label: 'Plugins',
        buttons: { idle: 'Añadir plugin', added: 'En la lista' },
        add: async (serverId, { slug }) => {
            await addVelocityPlugin(serverId, 'modrinth', slug);
            await listVelocityPlugins(serverId);
        },
    },
    datapacks: {
        label: 'Datapacks',
        buttons: { idle: 'Añadir al mundo', added: 'Añadido' },
        add: (serverId, { projectId }) => addDatapack(serverId, projectId),
    },
};
const MOD_KINDS = ['mods', 'modpacks', 'shaders', 'resourcepacks'];
const KINDS_BY_TYPE = {
    fabric: MOD_KINDS, neoforge: MOD_KINDS, forge: MOD_KINDS, quilt: MOD_KINDS,
    paper: ['plugins', 'datapacks'], folia: ['plugins', 'datapacks'], velocity: ['plugins'],
};
const ADD_LABELS = { idle: 'Añadir al pack', adding: 'Añadiendo…', added: 'En el pack' };
const IMPORT_LABELS = { idle: 'Importar', adding: 'Comprobando…' };

const view = {
    serverId: null,   // servidor al que pertenece el estado actual del panel
    seq: 0,           // se incrementa en cada petición; las respuestas viejas se descartan
    offset: 0,        // resultados ya cargados
    total: 0,
    loaded: false,
    timer: null,
    added: new Set(), // slugs añadidos en esta sesión del panel
};
// Nombres y slugs de los mods que ya están en el pack (lo rellena mods.js al listar).
let installed = new Set();
// Slugs de Modrinth de la lista de plugins (lo rellena plugins.js).
let installedPlugins = new Set();

const el = (id) => document.getElementById(id);
const selectedKind = () => el('pw-discover-kind')?.value || 'mods';

// --- Utilidades de presentación ---

// 1,2 M / 340 k: separador decimal español y una sola cifra decimal.
function formatCount(n) {
    const value = Number(n) || 0;
    const fmt = (v) => v.toLocaleString('es-ES', { maximumFractionDigits: 1 });
    if (value >= 1e6) return `${fmt(value / 1e6)} M`;
    if (value >= 1e3) return `${fmt(value / 1e3)} k`;
    return String(value);
}

function iconNode(hit) {
    const fallback = () => h('span', { className: 'pw-discover-icon pw-discover-icon--fallback', 'aria-hidden': 'true' },
        icon('puzzle', { size: 20 }));
    const src = safeHttpsUrl(hit.icon_url, ICON_HOSTS);
    if (!src) return fallback();
    const img = h('img', {
        className: 'pw-discover-icon', src, width: 40, height: 40, alt: '',
        loading: 'lazy', referrerpolicy: 'no-referrer',
    });
    img.onerror = () => img.replaceWith(fallback());
    return img;
}

// --- Estado de las tarjetas ---

function isInstalled(slug, title) {
    return installed.has(slug.toLowerCase()) || installed.has(title.toLowerCase());
}

// El botón se deshabilita en actionState.js según `data-state` y la operación en curso.
function setAddState(btn, state) {
    btn.dataset.state = state;
    btn.classList.toggle('is-done', state === 'added');
    const { kind } = btn.dataset;
    const labels = kind === 'modpacks' ? IMPORT_LABELS : { ...ADD_LABELS, ...KINDS[kind].buttons };
    btn.replaceChildren(iconText(state === 'added' ? 'check' : 'plus', labels[state]));
    applyActionState();
}

function expectedState(btn) {
    const { kind, slug, title } = btn.dataset;
    if (kind === 'modpacks') return 'idle';
    if (view.added.has(slug)) return 'added';
    if (kind === 'plugins') return installedPlugins.has(slug.toLowerCase()) ? 'added' : 'idle';
    if (kind === 'datapacks') return 'idle';
    return isInstalled(slug, title) ? 'added' : 'idle';
}

async function addHit(btn, projectId) {
    if (btn.dataset.state !== 'idle') return;
    const serverId = current.id;
    const { slug, kind } = btn.dataset;
    setAddState(btn, 'adding');
    try {
        await KINDS[kind].add(serverId, { slug, projectId });
        if (serverId === current.id) {
            view.added.add(slug);
            setAddState(btn, 'added');
        }
    } catch (err) {
        if (serverId === current.id) setAddState(btn, 'idle');
        toastError(err, 'No se pudo añadir');
    }
}

async function importHit(btn, projectId) {
    if (btn.dataset.state !== 'idle') return;
    const { id: serverId, mcVersion, type } = current;
    setAddState(btn, 'adding');
    try {
        const version = await invoke('modrinth_check_modpack', { projectId, mcVersion, loaderName: type });
        if (serverId !== current.id) return;
        const confirmed = await showConfirm(
            `¿Importar «${btn.dataset.title}» ${version.versionNumber} al pack de '${serverId}'?\n`
            + 'Se añadirán sus mods de Modrinth y su configuración. Lo que ya esté en el pack no se sustituye.',
            'Importar modpack', { danger: false, confirmLabel: 'Importar' });
        if (!confirmed || serverId !== current.id) return;
        setOperationBusy(true);
        await importModpack(serverId, projectId, version.versionId);
    } catch (err) {
        setOperationBusy(false);
        toastError(err, 'No se pudo importar el modpack');
    } finally {
        setAddState(btn, 'idle');
    }
}

function renderCard(hit) {
    const slug = String(hit.slug || hit.project_id || '');
    const title = String(hit.title || slug);
    const kind = selectedKind();
    const projectId = String(hit.project_id || '');
    const addBtn = h('button', {
        type: 'button', className: 'primary-btn pw-discover-add',
        dataset: { slug, title, state: 'idle', kind },
        'aria-label': kind === 'modpacks' ? `Importar ${title}` : `Añadir ${title}`,
    });
    addBtn.onclick = () => (kind === 'modpacks' ? importHit(addBtn, projectId) : addHit(addBtn, projectId));
    setAddState(addBtn, expectedState(addBtn));

    const clientOnly = kind === 'mods' && hit.server_side === 'unsupported';
    return h('article', { className: 'pw-discover-card' },
        h('div', { className: 'pw-discover-head' },
            iconNode(hit),
            h('div', { className: 'pw-discover-titles' },
                h('div', { className: 'pw-discover-title', title }, title),
                h('div', { className: 'pw-discover-author muted' }, hit.author ? `por ${hit.author}` : ''),
            ),
        ),
        h('p', { className: 'pw-discover-desc muted' }, hit.description || ''),
        h('div', { className: 'pw-discover-meta muted' },
            h('span', { title: 'Descargas' }, iconText('download', formatCount(hit.downloads), { size: 12 })),
            clientOnly ? h('span', {
                className: 'chip pw-discover-tag',
                title: 'Solo cliente: no hace falta en el servidor',
            }, 'Solo cliente') : null,
            kind === 'shaders' ? h('span', {
                className: 'chip pw-discover-tag',
                title: 'El pack necesita Iris (Fabric/NeoForge) u Oculus (Forge)',
            }, 'Requiere Iris/Oculus') : null,
        ),
        h('div', { className: 'pw-discover-foot' }, addBtn),
    );
}

// --- Estado del panel ---

function setStatus(text, { retry = false } = {}) {
    const status = el('pw-discover-status');
    if (!status) return;
    const children = [text];
    if (retry) {
        const btn = h('button', { type: 'button', className: 'secondary-btn btn-sm pw-discover-retry' },
            iconText('refresh-cw', 'Reintentar'));
        btn.onclick = () => fetchPage(false);
        children.push(' ', btn);
    }
    status.replaceChildren(...children);
}

function setBusy(busy) {
    el('pw-discover-grid')?.setAttribute('aria-busy', String(busy));
    const more = el('btn-pw-discover-more');
    if (more) more.disabled = busy;
}

function updateMoreButton() {
    el('btn-pw-discover-more')?.classList.toggle('hidden', !(view.offset < view.total));
}

async function fetchPage(append) {
    const seq = ++view.seq;
    const serverId = current.id;
    const query = (el('pw-discover-query')?.value || '').trim();
    const sort = el('pw-discover-sort')?.value || 'downloads';
    const offset = append ? view.offset : 0;
    setBusy(true);
    setStatus(append ? 'Cargando más…' : 'Buscando…');
    try {
        const res = await invoke('modrinth_search', {
            query, kind: selectedKind(), mcVersion: current.mcVersion, loaderName: current.type, sort, offset,
        });
        if (seq !== view.seq || serverId !== current.id) return;
        const hits = Array.isArray(res?.hits) ? res.hits : [];
        view.total = Number(res?.total_hits) || 0;
        view.offset = offset + hits.length;
        view.loaded = true;
        const grid = el('pw-discover-grid');
        if (!append) grid.replaceChildren();
        if (hits.length === 0 && !append) {
            grid.append(h('p', { className: 'pw-discover-empty muted' },
                query ? `Sin resultados para «${query}».` : 'Modrinth no devolvió resultados.'));
        }
        grid.append(...hits.map(renderCard));
        setStatus(view.total > 0 ? `${view.total.toLocaleString('es-ES')} resultados` : '');
    } catch {
        if (seq !== view.seq || serverId !== current.id) return;
        if (!append) el('pw-discover-grid')?.replaceChildren();
        setStatus('No se pudo consultar Modrinth.', { retry: true });
    } finally {
        if (seq === view.seq) {
            setBusy(false);
            updateMoreButton();
        }
    }
}

function runSearch() {
    clearTimeout(view.timer);
    view.offset = 0;
    fetchPage(false);
}

function togglePanel() {
    const panel = el('pw-discover');
    const btn = el('btn-pw-discover');
    if (!panel || !btn) return;
    const opening = panel.classList.contains('hidden');
    panel.classList.toggle('hidden', !opening);
    btn.setAttribute('aria-expanded', String(opening));
    if (opening && !view.loaded) runSearch();
}

// Vuelve el panel al estado inicial cuando cambia el servidor abierto.
function resetView() {
    clearTimeout(view.timer);
    view.serverId = current.id;
    view.seq++;
    view.offset = 0;
    view.total = 0;
    view.loaded = false;
    view.added = new Set();
    installed = new Set();
    installedPlugins = new Set();
    const query = el('pw-discover-query');
    if (query) query.value = '';
    const sort = el('pw-discover-sort');
    if (sort) sort.value = 'downloads';
    el('pw-discover-kind')?.replaceChildren(
        ...(KINDS_BY_TYPE[current.type] || []).map((k) => h('option', { value: k }, KINDS[k].label)));
    el('pw-discover-grid')?.replaceChildren();
    setStatus('');
    setBusy(false);
    updateMoreButton();
    el('pw-discover')?.classList.add('hidden');
    el('btn-pw-discover')?.setAttribute('aria-expanded', 'false');
}

// Los servidores de plugins usan la pestaña Plugins (Velocity no tiene la del pack).
function placePanel(inPlugins) {
    const btn = el('btn-pw-discover');
    const panel = el('pw-discover');
    const host = el('discover-plugins-host');
    if (!btn || !panel || !host) return;
    host.classList.toggle('hidden', !inPlugins);
    if (inPlugins) {
        host.append(btn, panel);
    } else {
        el('btn-pw-refresh-list')?.before(btn);
        el('pw-discover-anchor')?.after(panel);
    }
}

// Llamado al abrir un servidor: muestra el botón solo si su tipo tiene algo que buscar.
export function syncDiscoverAvailability() {
    const kinds = KINDS_BY_TYPE[current.type] || [];
    const supported = kinds.length > 0;
    el('btn-import-local-pack')?.classList.toggle('hidden', !kinds.includes('modpacks'));
    placePanel(kinds.includes('plugins'));
    el('btn-pw-discover')?.classList.toggle('hidden', !supported);
    if (view.serverId !== current.id) resetView();
    if (!supported) el('pw-discover')?.classList.add('hidden');
}

function refreshButtons() {
    for (const btn of document.querySelectorAll('.pw-discover-add')) {
        if (btn.dataset.state === 'adding') continue;
        const next = expectedState(btn);
        if (next !== btn.dataset.state) setAddState(btn, next);
    }
}

// Llamado por plugins.js cada vez que llega la lista de plugins.
export function setInstalledPlugins(plugins) {
    installedPlugins = new Set((plugins || [])
        .filter((p) => p.source === 'modrinth')
        .map((p) => String(p.value).toLowerCase()));
    refreshButtons();
}

// Llamado por mods.js cada vez que llega la lista instalada.
export function setInstalledMods(mods) {
    installed = new Set();
    for (const mod of mods || []) {
        if (mod.name) installed.add(String(mod.name).toLowerCase());
        const file = String(mod.toml_path || '').split('/').pop().toLowerCase();
        if (file.endsWith('.toml')) installed.add(file.replace(/\.pw\.toml$/, '').replace(/\.toml$/, ''));
    }
    refreshButtons();
}

export function initDiscover() {
    const local = el('btn-import-local-pack');
    if (local) local.onclick = async () => {
        const id = current.id;
        const confirmed = await showConfirm(
            `¿Elegir un pack para «${id}»? Se enviarán al agente el índice y las configuraciones de config/. Se omiten los archivos locales sin ficha y se conservan los existentes.`,
            'Importar modpack', { danger: false, confirmLabel: 'Elegir archivo' });
        if (!confirmed || current.id !== id) return;
        local.disabled = true;
        setOperationBusy(true);
        try {
            if (!await invoke('import_local_pack', { id })) setOperationBusy(false);
        } catch (err) {
            setOperationBusy(false);
            toastError(err, 'No se pudo importar el archivo');
        } finally {
            local.disabled = false;
        }
    };
    const toggle = el('btn-pw-discover');
    if (toggle) toggle.onclick = togglePanel;

    const query = el('pw-discover-query');
    if (query) {
        query.addEventListener('input', () => {
            clearTimeout(view.timer);
            view.timer = setTimeout(runSearch, SEARCH_DEBOUNCE_MS);
        });
    }

    const sort = el('pw-discover-sort');
    if (sort) sort.addEventListener('change', runSearch);

    el('pw-discover-kind')?.addEventListener('change', () => {
        el('pw-discover-grid')?.replaceChildren();
        runSearch();
    });

    const more = el('btn-pw-discover-more');
    if (more) more.onclick = () => fetchPage(true);
}
