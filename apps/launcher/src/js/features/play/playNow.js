// Vista "Jugar ahora": un botón que instala (o actualiza) el pack destacado del
// catálogo y entra al servidor del estudio, reutilizando el flujo de launcher.js.
import { createStore } from '../../core/store.js';
import {
    getProfiles, getBaseDirectory, getInstanceStatus, getAuthSession,
    saveProfileToDisk, syncSingleProfileFromDatabase,
} from '../../core/state.js';
import { invoke } from '../../core/tauri.js';
import { icon } from '../../core/icons.js';
import { createSafeImage } from '../../core/domSafety.js';
import { resolveRemoteEntry, resetLoaderVersionsCache, normalizeFabricEntry } from '../../core/loaderVersions.js';
import { isRunning, subscribeInstance } from '../../core/instanceState.js';
import { updateCardProgress } from '../../ui/ui.js';
import { iniciarJuego, sincronizarModpack } from '../instances/launcher.js';
import { setPackBrand } from './studio.js';
import { showPackMods, clearPackModsCache } from './packMods.js';

const CATALOG_TIMEOUT_MS = 8000;
// Campos del catálogo que, si cambian, hacen que el botón diga "Actualizar".
const UPDATE_FIELDS = ['bridge', 'mc_version', 'version_id', 'loader_name', 'loader_url', 'java_version'];

/**
 * phase: 'loading' | 'empty' | 'ready'
 * action: 'install' | 'update' | 'play'
 */
export const playStore = createStore({
    phase: 'loading',
    emptyText: '',
    id: null,
    pack: null,
    action: 'play',
    busy: false,
    syncing: false,
    running: false,
    percent: 0,
    label: '',
    message: '',
    isError: false,
});

const patch = (changes) => playStore.update((s) => ({ ...s, ...changes }));
const $ = (id) => document.getElementById(id);

export function serverOf(pack) {
    const s = pack?.server;
    if (!s || typeof s.address !== 'string' || !s.address) return null;
    const port = Number.isInteger(s.port) ? s.port : 25565;
    return { address: s.address, port };
}

export function decideAction(local, installed, rawRemote) {
    if (!local || !installed) return 'install';
    // El catálogo publica Fabric como `fabric-<loader>`; el perfil local guarda `fabric-loader-<loader>-<mc>`.
    const remote = (rawRemote.loader_name || '').toLowerCase() === 'fabric'
        ? normalizeFabricEntry(rawRemote) || rawRemote
        : rawRemote;
    const changed = UPDATE_FIELDS.some((f) => remote[f] != null && JSON.stringify(remote[f]) !== JSON.stringify(local[f]));
    return changed ? 'update' : 'play';
}

function withTimeout(promise, ms) {
    let timer;
    const timeout = new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error('Tiempo de espera agotado')), ms);
    });
    return Promise.race([promise, timeout]).finally(() => clearTimeout(timer));
}

const FEATURED_STORE = 'lumineria.featuredPack';

function readFeaturedStore() {
    try {
        const v = JSON.parse(localStorage.getItem(FEATURED_STORE) || 'null');
        return v && v.id && v.entry ? v : null;
    } catch {
        return null;
    }
}

async function showFeatured({ id, entry }) {
    const local = getProfiles()[id];
    let installed = false;
    if (local) {
        try { installed = (await getInstanceStatus(id)).installed; } catch (e) { console.warn(e); }
    }
    patch({
        phase: 'ready', id, pack: entry,
        action: decideAction(local, installed, entry),
        running: isRunning(id),
    });
}

// Se muestra al instante el último pack conocido (guardado en disco) y se comprueba el servidor
// por detrás: si cambió algo, la tarjeta se actualiza sola.
async function loadFeatured() {
    resetLoaderVersionsCache();
    const stored = readFeaturedStore();
    if (stored) {
        await showFeatured(stored);
    } else {
        patch({ phase: 'loading', message: '', isError: false });
    }
    try {
        const baseDir = await getBaseDirectory();
        const featured = await withTimeout(invoke('fetch_featured_pack', { baseDir }), CATALOG_TIMEOUT_MS);
        if (!featured) {
            if (!stored) patch({ phase: 'empty', emptyText: 'Todavía no hay un pack destacado. Vuelve a probar en un rato.' });
            return;
        }
        try { localStorage.setItem(FEATURED_STORE, JSON.stringify(featured)); } catch (e) { console.warn(e); }
        if (!stored || JSON.stringify(stored) !== JSON.stringify(featured)) {
            if (!playStore.get().busy) await showFeatured(featured);
        }
    } catch (e) {
        console.warn('Jugar ahora: catálogo no disponible:', e);
        if (stored) return; // se sigue con lo guardado
        const detail = String(e?.message || e || '').slice(0, 160);
        patch({ phase: 'empty', emptyText: `No pudimos conectar con Lumineria. Revisa tu conexión a internet.${detail ? ` (${detail})` : ''}` });
    }
}

let refreshing = false;

function paintRefresh(label, spin = false) {
    const btn = $('play-refresh-btn');
    btn.replaceChildren(icon('refresh-cw', { size: 16 }), label);
    btn.disabled = refreshing;
    btn.classList.toggle('is-busy', spin);
}

/** Botón «Actualizar»: pide el catálogo y la lista de mods otra vez, sin ocultar la tarjeta. */
async function refreshNow() {
    const s = playStore.get();
    if (refreshing || s.phase !== 'ready' || s.busy || s.syncing || s.running) return;
    refreshing = true;
    paintRefresh('Actualizando…', true);
    try {
        const baseDir = await getBaseDirectory();
        const featured = await withTimeout(
            invoke('fetch_featured_pack', { baseDir, force: true }),
            CATALOG_TIMEOUT_MS,
        );
        resetLoaderVersionsCache();
        clearPackModsCache($('play-mods'));
        if (featured) {
            const { id, entry } = featured;
            const local = getProfiles()[id];
            let installed = false;
            if (local) {
                try { installed = (await getInstanceStatus(id)).installed; } catch (e) { console.warn(e); }
            }
            patch({ id, pack: entry, action: decideAction(local, installed, entry), message: '', isError: false });
            showPackMods($('play-mods'), entry.packwiz_url);
            // Pack ya instalado: se verifican los mods y solo se baja lo que falte (Jugar queda bloqueado mientras tanto).
            if (local && installed) {
                paintRefresh('Comprobando…', true);
                try {
                    await sincronizarModpack(id, { silent: true });
                    clearPackModsCache($('play-mods'));
                    showPackMods($('play-mods'), entry.packwiz_url);
                } catch (e) {
                    console.warn('No se pudieron instalar los mods nuevos:', e);
                    patch({ message: 'No se pudieron instalar los mods nuevos. Inténtalo de nuevo.', isError: true });
                }
            }
        }
        refreshing = false;
        paintRefresh('Al día');
        setTimeout(() => { if (!refreshing) paintRefresh('Actualizar'); }, 2000);
    } catch (e) {
        console.warn('Actualizar: sin conexión:', e);
        refreshing = false;
        paintRefresh('Actualizar');
        patch({ message: 'No se pudo comprobar si hay novedades. Revisa tu conexión.', isError: true });
    }
}

async function installOrUpdate(id, pack, action) {
    if (action === 'install') {
        updateCardProgress(id, 3, 'Preparando la instalación...');
        const resolved = await resolveRemoteEntry(pack);
        await saveProfileToDisk(id, { ...resolved, is_official: true });
    } else if (action === 'update') {
        updateCardProgress(id, 3, 'Buscando actualizaciones...');
        await syncSingleProfileFromDatabase(id);
    } else {
        // Ya instalado: revisa mods nuevos; sin red se juega con lo que hay.
        updateCardProgress(id, 3, 'Buscando mods nuevos...');
        const profile = getProfiles()[id];
        try {
            await sincronizarModpack(id, { silent: true });
            profile.last_checked_at = Date.now();
            await saveProfileToDisk(id, profile);
        } catch (e) {
            console.warn('No se pudieron revisar los mods, se juega con los instalados:', e);
        }
    }
}

async function onMainClick() {
    const s = playStore.get();
    if (s.phase !== 'ready') return;

    if (s.busy) {
        document.dispatchEvent(new CustomEvent('lumineria:cancel-preparation', { detail: { id: s.id } }));
        return;
    }
    if (s.running) {
        try { await invoke('kill_instance', { profileId: s.id }); } catch (e) { console.warn(e); }
        return;
    }
    if (!getAuthSession()) {
        patch({ message: 'Inicia sesión para jugar.', isError: true });
        document.dispatchEvent(new CustomEvent('lumineria:require-login'));
        return;
    }

    patch({ busy: true, percent: 3, label: 'Empezando...', message: '', isError: false });
    try {
        await installOrUpdate(s.id, s.pack, s.action);
        await iniciarJuego(s.id, false, false, null, { server: serverOf(s.pack) });
    } catch (e) {
        console.error(e);
        patch({ message: `No se pudo preparar el pack: ${e?.message ?? e}`, isError: true });
        updateCardProgress(s.id, 0, '');
    } finally {
        patch({ busy: false, percent: 0, label: '' });
        refreshAction();
    }
}

async function refreshAction() {
    const { id, pack, phase } = playStore.get();
    if (phase !== 'ready') return;
    const local = getProfiles()[id];
    let installed = false;
    if (local) {
        try { installed = (await getInstanceStatus(id)).installed; } catch (e) { console.warn(e); }
    }
    patch({ action: decideAction(local, installed, pack), running: isRunning(id) });
}

const ACTION_TEXT = { install: 'Instalar', update: 'Actualizar', play: 'Jugar' };
const ACTION_ICON = { install: 'download', update: 'refresh-cw', play: 'play' };
const STATE_TEXT = {
    install: 'Aún no lo tienes. Lo instalamos todo por ti.',
    update: 'Hay una versión nueva disponible.',
    play: 'Todo al día y listo para jugar.',
};

function render(s) {
    $('play-loading').classList.toggle('hidden', s.phase !== 'loading');
    $('play-empty').classList.toggle('hidden', s.phase !== 'empty');
    $('play-card').classList.toggle('hidden', s.phase !== 'ready');
    $('play-empty-text').textContent = s.emptyText;
    if (s.phase !== 'ready') return;

    const sig = JSON.stringify([s.id, s.pack.title, s.pack.image, s.pack.mc_version, s.pack.loader_name, serverOf(s.pack)]);
    if ($('play-card').dataset.packSig !== sig) {
        $('play-card').dataset.packSig = sig;
        $('play-cover').replaceChildren(createSafeImage(s.pack.image || 'assets/logo.png', { className: 'play-cover-img' }));
        $('play-title').textContent = s.pack.title;
        $('play-version').textContent = s.pack.mc_version;
        $('play-loader').textContent = s.pack.loader_name;
        const server = serverOf(s.pack);
        $('play-server').textContent = server ? `Servidor: ${server.address}:${server.port}` : '';
    }
    setPackBrand(s.pack.studio);
    // En segundo plano: no bloquea el botón y no vuelve a pedir un pack ya cargado.
    showPackMods($('play-mods'), s.pack.packwiz_url);

    const btn = $('play-main-btn');
    let text;
    let iconName;
    if (s.busy) { text = 'Cancelar'; iconName = 'x'; }
    else if (s.running) { text = 'Detener'; iconName = 'x'; }
    else { text = ACTION_TEXT[s.action]; iconName = ACTION_ICON[s.action]; }
    if (s.syncing && !s.busy && !s.running) { text = 'Comprobando mods…'; iconName = 'loader'; }
    btn.replaceChildren(icon(iconName, { size: 24 }), text);
    btn.classList.toggle('btn-kill', s.busy || s.running);
    btn.disabled = s.syncing && !s.busy;
    $('play-refresh-btn').disabled = refreshing || s.syncing || s.busy;

    $('play-state').textContent = s.syncing && !s.busy ? 'Comprobando que tengas todos los mods…' : s.running ? 'Jugando ahora…' : s.busy ? 'Preparando todo...' : STATE_TEXT[s.action];

    const progress = $('play-progress');
    progress.classList.toggle('hidden', !s.busy);
    progress.setAttribute('aria-valuenow', String(s.percent));
    progress.setAttribute('aria-valuetext', s.label || `${s.percent}%`);
    $('play-progress-fill').style.width = `${s.percent}%`;
    $('play-progress-label').textContent = s.label;

    const msg = $('play-message');
    msg.textContent = s.message;
    msg.classList.toggle('error', s.isError);
}

export function showPlayNow() {
    const { phase, busy, running } = playStore.get();
    if (busy || running) return;
    if (phase === 'ready') refreshAction();
    else loadFeatured();
}

export function initPlayNow() {
    const retry = $('play-retry-btn');
    retry.replaceChildren(icon('refresh-cw'), 'Reintentar');
    retry.addEventListener('click', loadFeatured);
    $('play-main-btn').addEventListener('click', onMainClick);
    paintRefresh('Actualizar');
    $('play-refresh-btn').addEventListener('click', refreshNow);

    // Única suscripción al estado de la instancia (running/syncing/preparing) desde instanceState.
    subscribeInstance((id, st) => {
        if (id !== playStore.get().id) return;
        const actual = playStore.get();
        if (actual.busy && st.percent > 0 && (st.percent !== actual.percent || (st.label && st.label !== actual.label))) {
            patch({ percent: st.percent, label: st.label || actual.label });
        }
        patch({
            running: st.phase === 'running',
            syncing: st.phase === 'syncing',
            ...(st.phase === 'running' ? { message: '' } : {}),
        });
        if (st.phase === 'idle') refreshAction();
    });
    playStore.subscribe(render);
    render(playStore.get());

    document.addEventListener('lumineria:status', (e) => {
        const { text } = e.detail;
        if (/^Error|^Descarga cancelada/.test(text)) patch({ message: text, isError: text.startsWith('Error') });
    });
}
