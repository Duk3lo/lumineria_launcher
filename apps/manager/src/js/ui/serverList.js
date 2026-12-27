import { matchesFilter, projectMode, modeLabels } from '../features/projectMode.js';
import { h } from '../utils/dom.js';
import { STATE } from '../core/state.js';
import { EVENTS, emit } from '../core/events.js';
import { packActions } from './packActions.js';

const PLACEHOLDER_COLORS = ['#6366f1', '#0ea5e9', '#10b981', '#f59e0b', '#ec4899', '#8b5cf6', '#14b8a6'];

// Icono real del servidor o, si no tiene, una inicial con un color estable por id.
function avatar(server, name) {
    if (server.icon) {
        return h('div', { className: 'server-card-avatar' },
            h('img', { src: `data:image/png;base64,${server.icon}`, alt: '' }));
    }
    let hash = 0;
    for (const ch of String(server.id)) hash = (hash * 31 + ch.charCodeAt(0)) >>> 0;
    const tile = h('div', { className: 'server-card-avatar is-placeholder', 'aria-hidden': 'true' },
        (name.trim()[0] || '?').toUpperCase());
    tile.style.background = PLACEHOLDER_COLORS[hash % PLACEHOLDER_COLORS.length];
    return tile;
}

function lastServerId() {
    try { return localStorage.getItem('lumineria.lastServerId'); } catch { return null; }
}

let filter = 'all';
export function renderServers(servers) {
    const items = servers;
    for (const mode of ['all', 'packs', 'servers']) {
        const button = document.getElementById('library-' + mode);
        button.setAttribute('aria-pressed', String(filter === mode));
        button.onclick = () => { filter = mode; renderServers(items); };
    }
    if (filter !== 'all') servers = items.filter(s => matchesFilter(s, filter));
    const grid = document.getElementById('server-grid');
    grid.replaceChildren();

    if (servers.length === 0) {
        const create = h('button', { type: 'button', className: 'primary-btn' }, '+ Crear el primero');
        create.onclick = () => document.getElementById(filter === 'packs' ? 'btn-new-pack' : 'btn-new-server').click();
        grid.append(h('div', { className: 'empty-state' },
            h('p', {}, filter === 'packs' ? 'Creá un modpack sin instalar un servidor.' : 'Todavía no hay proyectos en esta vista.'),
            create,
        ));
        return;
    }

    const lastId = lastServerId();

    // Tras reconectar automáticamente, se vuelve al último servidor abierto (una sola vez).
    if (STATE.autoOpenLast) {
        STATE.autoOpenLast = false;
        const last = servers.find(s => s.id === lastId);
        if (last) queueMicrotask(() => emit(EVENTS.OPEN_SERVER, last));
    }

    servers.forEach(server => {
        const card = document.createElement('div');
        card.className = 'profile-card';

        const isRunning = server.status === 'running';
        const stateClass = server.pack_only ? 'is-pack' : (isRunning ? 'is-running' : '');
        const stateText = server.pack_only ? (server.saved_server ? 'Servidor desactivado' : 'Solo modpack') : (isRunning ? 'En marcha' : 'Detenido');
        const name = server.display_name ?? '';

        // Todo lo que viene del server.env se inserta como texto (o como src de imagen
        // generado aquí), nunca como HTML.
        card.append(
            h('div', { className: 'server-card' },
                h('div', { className: 'server-card-top' },
                    avatar(server, name),
                    h('div', { className: 'server-card-title' },
                        h('h3', { title: name }, name),
                        h('span', { className: `server-card-state ${stateClass}` }, stateText),
                    ),
                ),
                h('div', { className: 'server-card-tags' },
                    h('span', { className: 'chip' }, String(server.server_type || '').toUpperCase()),
                    h('span', { className: 'chip' }, `MC ${server.mc_version ?? ''}`),
                    !server.pack_only && h('span', { className: 'chip' }, modeLabels[projectMode(server)]),
                    server.id === lastId && h('span', { className: 'chip is-accent' }, 'Último usado'),
                ),
                h('div', { className: 'server-card-foot' },
                    h('span', {}, server.pack_only ? (server.saved_server ? 'Solo modpack · servidor guardado' : 'Sin servidor de juego') : server.source_pack ? `${server.source_pack} · ${server.pack_revision?.slice(0,8) || ''} · Puerto` : 'Puerto'),
                    !server.pack_only && h('code', {}, String(server.port ?? '')),
                ),
                packActions(server),
            ),
        );

        // Accesible por teclado y táctil: la tarjeta es un botón, el resalte también va con foco.
        card.tabIndex = 0;
        card.setAttribute('role', 'button');
        card.setAttribute('aria-label', `Abrir ${server.pack_only ? "modpack" : "servidor"} ${server.display_name ?? server.id}`);
        card.addEventListener('click', () => emit(EVENTS.OPEN_SERVER, server));
        card.addEventListener('keydown', (e) => {
            if (e.key === 'Enter' || e.key === ' ') {
                e.preventDefault();
                emit(EVENTS.OPEN_SERVER, server);
            }
        });


        grid.appendChild(card);
    });
}