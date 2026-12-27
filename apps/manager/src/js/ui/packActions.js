// Acciones rápidas de cada modpack en la biblioteca: destacar, marca y publicar.
import { invoke } from '../core/tauri.js';
import { EVENTS, emit, on } from '../core/events.js';
import { serversStore } from '../core/appState.js';
import { publishModpack } from '../features/actions.js';
import { showConfirm } from './confirmModal.js';
import { toastError } from './toast.js';
import { h } from '../utils/dom.js';

const WAIT_MS = 3 * 60 * 1000;
let supported = false;
// Packs con una publicación en marcha → su estado al pulsar, para saber cuándo cambió.
const working = new Map();

const stateOf = server => JSON.stringify(server.publication ?? null);
/** Se vuelve a pintar la biblioteca con los mismos datos. */
const repaint = () => serversStore.set([...serversStore.get()]);

/** El agente conectado sabe destacar y dar marca a cada pack. */
export function setPackActionsSupported(value) {
    supported = value;
    working.clear();
}

async function run(server, action) {
    const mark = { state: stateOf(server), until: Date.now() + WAIT_MS };
    working.set(server.id, mark);
    repaint();
    try {
        await action();
    } catch (e) {
        working.delete(server.id);
        repaint();
        toastError(String(e));
    }
}

function isWorking(server) {
    const mark = working.get(server.id);
    if (!mark) return false;
    if (mark.state === stateOf(server) && Date.now() < mark.until) return true;
    working.delete(server.id);
    return false;
}

async function publish(server, featured) {
    const text = 'Se subirá la versión actual del pack y los jugadores podrán descargarla.' +
        (featured ? '\nTambién quedará como destacado en «Jugar ahora».' : '');
    if (!await showConfirm(text, 'Publicar ' + server.display_name)) return;
    await run(server, () => publishModpack(server.id, server.publication?.key || server.id, null, featured));
}

function toggleFeatured(server) {
    // Un pack sin publicar no está en el catálogo: se publica ya destacado.
    if (!server.publication) return publish(server, true);
    return run(server, () => invoke('set_pack_featured', { id: server.id, featured: !server.publication.featured }));
}

/** Fila de botones de la tarjeta, o `null` si no es un modpack publicable. */
export function packActions(server) {
    if (!supported || !server.has_pack) return null;
    const { publication } = server;
    const busy = isWorking(server);
    const featured = Boolean(publication?.featured);
    const button = (text, onclick, props = {}) => {
        const node = h('button', { type: 'button', className: 'secondary-btn btn-sm', disabled: busy, ...props }, text);
        node.onclick = onclick;
        return node;
    };
    const row = h('div', { className: 'server-card-actions' },
        button(featured ? '★ Destacado' : '☆ Destacar', () => toggleFeatured(server), {
            'aria-pressed': String(featured), title: 'El pack que se ve en «Jugar ahora» del launcher',
        }),
        button('Marca', () => emit(EVENTS.OPEN_STUDIO, server.id), { title: 'Nombre, colores, logo y portada de este modpack' }),
        (busy || !publication || publication.pending) && button(
            busy ? 'Publicando…' : publication ? 'Publicar cambios' : 'Publicar',
            () => publish(server, null), { className: 'primary-btn btn-sm' }),
    );
    // La tarjeta entera abre el pack: sus botones no.
    for (const type of ['click', 'keydown']) row.addEventListener(type, e => e.stopPropagation());
    return row;
}

on(EVENTS.AGENT_ERROR, () => {
    if (!working.size) return;
    working.clear();
    repaint();
});
