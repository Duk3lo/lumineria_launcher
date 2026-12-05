import { h } from '../utils/dom.js';
import { STATE } from '../core/state.js';
import { EVENTS, emit } from '../core/events.js';

function lastServerId() {
    try { return localStorage.getItem('lumineria.lastServerId'); } catch { return null; }
}

export function renderServers(servers) {
    const grid = document.getElementById('server-grid');
    grid.replaceChildren();

    if (servers.length === 0) {
        const create = h('button', { type: 'button', className: 'primary-btn' }, '+ Crear el primero');
        create.onclick = () => document.getElementById('btn-new-server').click();
        grid.append(h('div', { className: 'empty-state' },
            h('p', {}, 'Todavía no hay servidores. Crea el primero para empezar a jugar con tus amigos.'),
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
        const dotColor = isRunning ? '#a6e3a1' : '#f38ba8';

        // Todo lo que viene del server.env (display_name, server_type, mc_version)
        // se puede editar a mano: se inserta como texto, nunca como HTML.
        const badgeStyle = 'background: #45475a; padding: 4px 8px; border-radius: 4px; font-size: 0.8rem;';
        card.append(
            h('div', { style: 'padding: 20px; background: #313244; border-radius: 10px; cursor: pointer; transition: 0.2s; border: 1px solid #45475a;' },
                h('div', { style: 'display: flex; justify-content: space-between; align-items: center; margin-bottom: 15px;' },
                    h('h3', { style: 'margin: 0; font-size: 1.2rem; color: #cdd6f4;' }, server.display_name ?? ''),
                    !server.pack_only && h('span', {
                        style: `color: ${dotColor}; font-size: 1.2rem;`,
                        title: isRunning ? 'En marcha' : 'Detenido',
                        'aria-label': isRunning ? 'En marcha' : 'Detenido',
                    }, '●'),
                ),
                h('div', { style: 'display: flex; gap: 5px; flex-wrap: wrap;' },
                    h('span', { className: 'badge', style: badgeStyle }, String(server.server_type || '').toUpperCase()),
                    h('span', { className: 'badge', style: badgeStyle }, `MC: ${server.mc_version ?? ''}`),
                    server.pack_only && h('span', { className: 'badge', style: badgeStyle }, 'Solo pack'),
                    server.id === lastId && h('span', { className: 'badge', style: badgeStyle + ' color: #cba6f7;' }, 'Último usado'),
                ),
            ),
        );

        // Accesible por teclado y táctil: la tarjeta es un botón, el resalte también va con foco.
        card.tabIndex = 0;
        card.setAttribute('role', 'button');
        card.setAttribute('aria-label', `Abrir servidor ${server.display_name ?? server.id}`);
        card.addEventListener('click', () => emit(EVENTS.OPEN_SERVER, server));
        card.addEventListener('keydown', (e) => {
            if (e.key === 'Enter' || e.key === ' ') {
                e.preventDefault();
                emit(EVENTS.OPEN_SERVER, server);
            }
        });

        card.onmouseover = () => card.firstElementChild.style.borderColor = '#cba6f7';
        card.onmouseout = () => card.firstElementChild.style.borderColor = '#45475a';
        card.addEventListener('focus', () => card.firstElementChild.style.borderColor = '#cba6f7');
        card.addEventListener('blur', () => card.firstElementChild.style.borderColor = '#45475a');

        grid.appendChild(card);
    });
}