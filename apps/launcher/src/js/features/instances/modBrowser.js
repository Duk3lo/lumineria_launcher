import { placeholders } from '../../ui/loading.js';
import { invoke } from '../../core/tauri.js';
import { getInstanceDir } from '../../core/state.js';
import { createEl } from '../../core/domSafety.js';
import { icon } from '../../core/icons.js';
import { showAlert, showConfirm } from '../../ui/dialogs.js';
import { revisarDependencias } from './dependencies.js';

const PAGE_SIZE = 24;
const SEARCH_DEBOUNCE_MS = 350;

const els = {
    search: document.getElementById('modbrowser-search-input'),
    sort: document.getElementById('modbrowser-sort'),
    status: document.getElementById('modbrowser-status'),
    grid: document.getElementById('modbrowser-grid'),
    more: document.getElementById('modbrowser-more'),
    userSection: document.getElementById('user-mods-section'),
    userList: document.getElementById('user-mods-list'),
};

// Contexto de la instancia activa. `gen` cambia en cada configuración para
// descartar respuestas de peticiones de una instancia anterior.
let ctx = null;
let gen = 0;

// Estado de la rejilla "Descubrir" para la instancia actual.
let browse = null;
let requestSeq = 0;
let debounceTimer = null;

// project_id instalados por el usuario y peticiones de instalación en curso.
let installedIds = new Set();
const pendingIds = new Set();

/**
 * Configura el navegador para la instancia indicada. `own` indica si la
 * instancia admite mods propios (no publicada y con loader distinto de Vanilla).
 * `onChanged` se llama tras instalar o quitar un mod.
 */
export async function setModBrowserInstance({ profileId, mcVersion, loaderName, own, onChanged }) {
    const sameProfile = ctx && ctx.profileId === profileId;
    gen += 1;
    const myGen = gen;

    ctx = { profileId, mcVersion, loaderName, own, onChanged, instanceDir: null };

    if (!sameProfile) {
        resetBrowse();
        installedIds = new Set();
        els.userList.replaceChildren();
        els.userSection.classList.add('hidden');
    }

    if (!own) {
        resetBrowse();
        els.userSection.classList.add('hidden');
        els.grid.replaceChildren();
        setStatus(null);
        els.more.classList.add('hidden');
        return;
    }

    try {
        const instanceDir = await getInstanceDir(profileId);
        if (myGen !== gen) return;
        ctx.instanceDir = instanceDir;
        const list = await invoke('list_user_mods', { instanceDir });
        if (myGen !== gen) return;
        applyUserModList(list);
    } catch (e) {
        if (myGen !== gen) return;
        console.error('No se pudieron leer los mods propios:', e);
    }

    if (!browse) ensureFirstPage();
}

/** Carga los resultados por defecto (populares) si aún no se han pedido. */
export function ensureBrowseLoaded() {
    if (!ctx || !ctx.own) return;
    if (!browse) ensureFirstPage();
}

function ensureFirstPage() {
    browse = { query: els.search.value.trim(), sort: els.sort.value, offset: 0, total: 0, loaded: false, loading: false, failedReset: true };
    loadPage({ reset: true });
}

function resetBrowse() {
    browse = null;
    clearTimeout(debounceTimer);
    requestSeq += 1;
    els.grid.replaceChildren();
    setStatus(null);
    els.more.classList.add('hidden');
    els.search.value = '';
    els.sort.value = 'downloads';
}

async function loadPage({ reset }) {
    if (!ctx || !browse) return;
    const myGen = gen;
    const seq = ++requestSeq;
    const offset = reset ? 0 : browse.offset;
    const query = browse.query;
    const sort = browse.sort;
    browse.loading = true;

    if (reset) {
        if (!els.grid.childElementCount) els.grid.replaceChildren(...placeholders(6, 'tile'));
        setStatus('Cargando mods…');
        els.more.classList.add('hidden');
    } else {
        els.more.disabled = true;
        els.more.textContent = 'Cargando…';
    }

    try {
        const result = await invoke('modrinth_search', {
            query,
            mcVersion: ctx.mcVersion,
            loaderName: ctx.loaderName,
            sort,
            offset,
        });
        if (myGen !== gen || seq !== requestSeq) return;

        const hits = Array.isArray(result?.hits) ? result.hits : [];
        const total = Number(result?.total_hits) || 0;
        browse.loading = false;
        browse.loaded = true;
        browse.failedReset = false;
        browse.total = total;
        browse.offset = offset + PAGE_SIZE;

        if (reset) els.grid.replaceChildren();
        hits.forEach(hit => els.grid.appendChild(buildCard(hit)));
        paintInstallButtons();

        if (reset && hits.length === 0) {
            setStatus(query ? `No hay mods que coincidan con «${query}».` : 'No hay mods disponibles para esta versión.');
        } else {
            setStatus(reset ? `${formatNumber(total)} resultados` : null);
        }
        updateMoreButton();
    } catch (e) {
        if (myGen !== gen || seq !== requestSeq) return;
        browse.loading = false;
        browse.failedReset = reset;
        console.error('Error al buscar mods:', e);
        if (reset) {
            if (els.grid.querySelector('.loading-tile')) els.grid.replaceChildren();
            setStatus(`No se pudieron cargar los mods: ${e}`, { retry: true });
        } else {
            updateMoreButton();
            setStatus(`No se pudieron cargar más mods: ${e}`, { retry: true });
        }
    }
}

function updateMoreButton() {
    const hasMore = !!browse && browse.loaded && browse.offset < browse.total;
    els.more.classList.toggle('hidden', !hasMore);
    els.more.disabled = false;
    els.more.textContent = 'Cargar más';
}

/** Muestra un mensaje discreto en la barra de estado; `retry` añade el botón «Reintentar». */
function setStatus(message, { retry = false } = {}) {
    if (!message) {
        els.status.replaceChildren();
        els.status.classList.add('hidden');
        return;
    }
    els.status.classList.remove('hidden');
    const children = [createEl('span', { className: 'mod-browser-status-text', text: message })];
    if (retry) {
        children.push(createEl('button', {
            className: 'secondary-btn mod-browser-retry',
            text: 'Reintentar',
            attrs: { type: 'button' },
        }));
    }
    els.status.replaceChildren(...children);
}

function buildCard(hit) {
    const projectId = String(hit.project_id || '');
    const title = hit.title || hit.slug || 'Mod sin título';

    const installBtn = createEl('button', {
        className: 'primary-btn mod-install-btn',
        text: 'Instalar',
        attrs: { type: 'button', 'data-project-id': projectId },
    });
    installBtn.addEventListener('click', () => installMod(hit, installBtn));

    const foot = createEl('div', { className: 'mod-card-foot' }, [
        createEl('span', { className: 'mod-card-downloads', text: `${formatDownloads(hit.downloads)} descargas` }),
    ]);
    if (hit.server_side === 'unsupported') {
        foot.appendChild(createEl('span', { className: 'mod-badge', text: 'Solo cliente' }));
    }
    foot.appendChild(installBtn);

    const card = createEl('article', { className: 'mod-card', attrs: { 'data-project-id': projectId } }, [
        createEl('div', { className: 'mod-card-head' }, [
            iconNode(hit.icon_url, 'mod-card-icon'),
            createEl('div', { className: 'mod-card-title-block' }, [
                createEl('h4', { className: 'mod-card-title', text: title, attrs: { title } }),
                createEl('span', { className: 'mod-card-author', text: hit.author ? `por ${hit.author}` : '' }),
            ]),
        ]),
        createEl('p', { className: 'mod-card-desc', text: hit.description || '' }),
        foot,
    ]);
    return card;
}

/** Actualiza el texto y estado de todos los botones «Instalar» de la rejilla. */
function paintInstallButtons() {
    els.grid.querySelectorAll('.mod-install-btn').forEach(btn => {
        const id = btn.dataset.projectId;
        if (pendingIds.has(id)) {
            btn.textContent = 'Instalando…';
            btn.disabled = true;
        } else if (installedIds.has(id)) {
            btn.textContent = 'Instalado';
            btn.disabled = true;
        } else {
            btn.textContent = 'Instalar';
            btn.disabled = false;
        }
    });
}

async function installMod(hit, btn) {
    if (!ctx || !ctx.instanceDir) return;
    const projectId = String(hit.project_id || '');
    if (!projectId || pendingIds.has(projectId)) return;
    const myGen = gen;
    const target = ctx;

    pendingIds.add(projectId);
    paintInstallButtons();
    btn.textContent = 'Instalando…';

    try {
        const list = await invoke('install_user_mod', {
            profileId: target.profileId,
            instanceDir: target.instanceDir,
            mcVersion: target.mcVersion,
            loaderName: target.loaderName,
            projectId,
            title: hit.title || hit.slug || projectId,
            iconUrl: hit.icon_url || null,
        });
        if (myGen === gen) applyUserModList(list);
        await revisarDependencias(target);
        pendingIds.delete(projectId);
        if (myGen !== gen) return;
        applyUserModList(await invoke('list_user_mods', { instanceDir: target.instanceDir }));
        target.onChanged?.();
    } catch (e) {
        pendingIds.delete(projectId);
        if (myGen !== gen) return;
        paintInstallButtons();
        await showAlert(`No se pudo instalar el mod: ${e}`);
    }
}

async function removeMod(mod, btn) {
    if (!ctx || !ctx.instanceDir) return;
    const myGen = gen;
    const target = ctx;

    const ok = await showConfirm(`¿Quitar "${mod.title || mod.filename}" de esta instancia?`);
    if (!ok || myGen !== gen) return;

    btn.disabled = true;
    try {
        const list = await invoke('remove_user_mod', {
            instanceDir: target.instanceDir,
            projectId: mod.project_id,
        });
        if (myGen !== gen) return;
        applyUserModList(list);
        target.onChanged?.();
    } catch (e) {
        if (myGen !== gen) return;
        btn.disabled = false;
        await showAlert(`No se pudo quitar el mod: ${e}`);
    }
}

function applyUserModList(list) {
    const mods = Array.isArray(list) ? list : [];
    installedIds = new Set(mods.map(m => String(m.project_id)));
    renderUserMods(mods);
    paintInstallButtons();
}

function renderUserMods(mods) {
    if (!ctx || !ctx.own) {
        els.userSection.classList.add('hidden');
        return;
    }
    els.userSection.classList.remove('hidden');

    if (mods.length === 0) {
        els.userList.replaceChildren(createEl('p', {
            className: 'mods-empty-state',
            text: 'Aún no has añadido mods desde Descubrir.',
        }));
        return;
    }

    els.userList.replaceChildren(...mods.map(mod => {
        const title = mod.title || mod.filename || mod.project_id;
        const meta = [mod.version || mod.filename || ''];
        const badges = [];
        if (mod.is_dependency) badges.push(createEl('span', { className: 'mod-badge', text: 'dependencia' }));

        const removeBtn = createEl('button', {
            className: 'secondary-btn mod-remove-btn',
            text: 'Quitar',
            attrs: { type: 'button' },
        });
        removeBtn.addEventListener('click', () => removeMod(mod, removeBtn));

        return createEl('div', { className: 'mod-row user-mod-row' }, [
            iconNode(mod.icon_url, 'mod-icon user-mod-icon'),
            createEl('div', { className: 'mod-info' }, [
                createEl('span', { className: 'mod-name', text: title }),
                createEl('span', { className: 'mod-meta', text: meta.join(' · ') }),
            ]),
            ...badges,
            removeBtn,
        ]);
    }));
}

/** Icono remoto https con fallback al símbolo «puzzle» si falta o no carga. */
function iconNode(url, className) {
    const wrap = createEl('div', { className });
    const safe = safeHttpsUrl(url);
    if (!safe) {
        wrap.appendChild(icon('puzzle'));
        return wrap;
    }
    const img = createEl('img', { attrs: { alt: '', 'aria-hidden': 'true' } });
    img.loading = 'lazy';
    img.decoding = 'async';
    img.referrerPolicy = 'no-referrer';
    img.addEventListener('error', () => img.replaceWith(icon('puzzle')), { once: true });
    img.src = safe;
    wrap.appendChild(img);
    return wrap;
}

function safeHttpsUrl(url) {
    if (typeof url !== 'string' || !url) return null;
    try {
        const parsed = new URL(url);
        return parsed.protocol === 'https:' ? parsed.href : null;
    } catch {
        return null;
    }
}

function formatNumber(n) {
    return Number(n || 0).toLocaleString('es-ES');
}

/** 1234567 → "1,2 M"; 340000 → "340 k"; 950 → "950". */
export function formatDownloads(n) {
    const value = Number(n) || 0;
    if (value >= 1_000_000) return `${(value / 1_000_000).toLocaleString('es-ES', { maximumFractionDigits: 1 })} M`;
    if (value >= 1_000) {
        const digits = value >= 10_000 ? 0 : 1;
        return `${(value / 1_000).toLocaleString('es-ES', { maximumFractionDigits: digits })} k`;
    }
    return String(value);
}

function onQueryInput() {
    clearTimeout(debounceTimer);
    debounceTimer = setTimeout(() => {
        if (!browse) return;
        const query = els.search.value.trim();
        if (query === browse.query) return;
        browse.query = query;
        loadPage({ reset: true });
    }, SEARCH_DEBOUNCE_MS);
}

function onSortChange() {
    if (!browse) return;
    browse.sort = els.sort.value;
    clearTimeout(debounceTimer);
    loadPage({ reset: true });
}

els.search?.addEventListener('input', onQueryInput);
els.sort?.addEventListener('change', onSortChange);
els.more?.addEventListener('click', () => {
    if (browse && !browse.loading) loadPage({ reset: false });
});
els.status?.addEventListener('click', (e) => {
    if (!e.target.closest('.mod-browser-retry') || !browse) return;
    loadPage({ reset: browse.failedReset });
});
