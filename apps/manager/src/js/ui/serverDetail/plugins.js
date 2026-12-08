import {
    listVelocityPlugins, addVelocityPlugin, removeVelocityPlugin,
    setVelocityMcVersionHint, syncVelocityPluginsNow,
} from '../../features/actions.js';
import { showConfirm } from '../confirmModal.js';
import { toast, toastWarning } from '../toast.js';
import { withGuard } from '../guard.js';
import { current } from '../../core/appState.js';
import { setInstalledPlugins } from './discover.js';
import { h } from '../../utils/dom.js';
import { icon, iconText } from '../../core/icons.js';


export function handleVelocityPluginsListEvent(data) {
    if (data.id !== current.id) return;
    setInstalledPlugins(data.plugins);
    renderVelocityPlugins(data.plugins);
}

function renderVelocityPlugins(plugins) {
    const container = document.getElementById('vp-plugins-list');
    if (!container) return;
    if (!plugins || plugins.length === 0) {
        container.innerHTML = `<p style="color:#6c7086; text-align:center; margin:20px 0;">No hay plugins configurados todavía.</p>`;
        return;
    }
    const sourceLabel = { modrinth: 'Modrinth', github: 'GitHub', direct: 'Directo' };
    const sourceIcon = { modrinth: 'package', github: 'external-link', direct: 'link' };
    const sourceColor = { modrinth: '#a6e3a1', github: '#89b4fa', direct: '#fab387' };
    container.replaceChildren(...plugins.map(p => {
        const removeBtn = h('button', {
            className: 'secondary-btn vp-remove-btn',
            style: 'color:#f38ba8; border-color:#f38ba8; font-size:0.8em; padding:4px 10px; min-width:40px; min-height:32px;',
            title: 'Quitar plugin', 'aria-label': `Quitar plugin ${p.value}`,
        }, icon('trash'));
        removeBtn.onclick = async () => {
            const ok = await showConfirm(`¿Quitar '${p.value}' de la lista?`, 'Quitar plugin');
            if (!ok) return;
            const serverId = current.id;
            await removeVelocityPlugin(serverId, p.source, p.value);
            listVelocityPlugins(serverId);
            // Quitarlo solo edita la lista (no hay archivo que mover): deshacer es volver a añadirlo.
            toast(`Quitado de la lista: ${p.value}`, 'success', {
                duration: 10000,
                action: {
                    label: 'Deshacer',
                    onClick: async () => {
                        await addVelocityPlugin(serverId, p.source, p.value);
                        listVelocityPlugins(serverId);
                    },
                },
            });
        };
        return h('div', { style: 'display:flex; justify-content:space-between; align-items:center; padding:8px; border-bottom:1px solid #313244;' },
            h('div', {},
                h('span', { style: `color:${sourceColor[p.source] || '#cdd6f4'}; font-size:0.75em; font-weight:bold;` },
                    sourceIcon[p.source] ? iconText(sourceIcon[p.source], sourceLabel[p.source]) : (sourceLabel[p.source] || p.source)),
                h('div', { style: 'font-family:monospace; color:#cdd6f4;' }, p.value),
            ),
            removeBtn,
        );
    }));
}

export function initPluginsTab() {
    const btnUpdateVelocityPlugins = document.getElementById('btn-update-velocity-plugins');
    if (btnUpdateVelocityPlugins) {
        withGuard(btnUpdateVelocityPlugins, async () => {
            const ok = await showConfirm(
                `Esto va a:\n• Volver a chequear Modrinth/GitHub/enlaces directos\n• Detener y reiniciar el servidor si estaba corriendo\n\n¿Continuar?`,
                'Actualizar Plugins de Velocity'
            );
            if (!ok) return;
            await syncVelocityPluginsNow(current.id);
        }, 'Actualizando...');
    }

    const btnAddModrinth = document.getElementById('btn-vp-add-modrinth');
    if (btnAddModrinth) {
        withGuard(btnAddModrinth, async () => {
            const input = document.getElementById('vp-add-modrinth');
            const value = input.value.trim();
            if (!value) return;
            await addVelocityPlugin(current.id, 'modrinth', value);
            input.value = '';
            listVelocityPlugins(current.id);
        }, 'Añadiendo...');
    }

    const btnAddGithub = document.getElementById('btn-vp-add-github');
    if (btnAddGithub) {
        withGuard(btnAddGithub, async () => {
            const input = document.getElementById('vp-add-github');
            const value = input.value.trim();
            if (!value) return;
            if (!value.includes('/')) return void toastWarning("Formato esperado: autor/repositorio");
            await addVelocityPlugin(current.id, 'github', value);
            input.value = '';
            listVelocityPlugins(current.id);
        }, 'Añadiendo...');
    }

    const btnAddDirect = document.getElementById('btn-vp-add-direct');
    if (btnAddDirect) {
        withGuard(btnAddDirect, async () => {
            const input = document.getElementById('vp-add-direct');
            const value = input.value.trim();
            if (!value) return;
            if (!/^https?:\/\//i.test(value)) return void toastWarning("Tiene que ser una URL http(s) completa.");
            await addVelocityPlugin(current.id, 'direct', value);
            input.value = '';
            listVelocityPlugins(current.id);
        }, 'Añadiendo...');
    }

    const btnVpRefresh = document.getElementById('btn-vp-refresh');
    if (btnVpRefresh) btnVpRefresh.onclick = () => listVelocityPlugins(current.id);

    const btnVpSaveMcHint = document.getElementById('btn-vp-save-mc-hint');
    if (btnVpSaveMcHint) {
        withGuard(btnVpSaveMcHint, async () => {
            const value = document.getElementById('vp-mc-version-hint').value.trim();
            await setVelocityMcVersionHint(current.id, value || null);
        }, 'Guardando...');
    }
}
