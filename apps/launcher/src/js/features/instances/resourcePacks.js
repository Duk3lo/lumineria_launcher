import { placeholders } from '../../ui/loading.js';
import { getInstanceDir } from '../../core/state.js';
import { invoke } from '../../core/tauri.js';
import { createEl, setMessage } from '../../core/domSafety.js';
import { icon } from '../../core/icons.js';
import { showConfirm, showAlert } from '../../ui/dialogs.js';

let generation = 0;

export async function renderResourcePacksForInstance(profileId, kind = 'resourcepacks', mcVersion) {
    const current = ++generation;
    const shaders = kind === 'shaders';
    const el = id => document.getElementById((shaders ? 'sp-' : 'rp-') + id);
    const input = el('search-input');
    const list = el('list');
    const count = el('count-label');
    const back = el('back');
    const message = text => setMessage(list, 'mods-empty-state', text);
    let instanceDir;
    let installed = [];
    let request = 0;

    async function run(action) {
        try {
            await action();
        } catch (error) {
            if (current === generation) await showAlert(String(error));
        }
    }

    async function change(command, params = {}) {
        await invoke(command, { instanceDir, kind, ...params });
        if (current === generation) await renderResourcePacksForInstance(profileId, kind, mcVersion);
    }

    function row(title, description, action) {
        const info = createEl('div', { className: 'mod-info' }, [
            createEl('span', { className: 'mod-name', text: title }),
            createEl('span', { className: 'mod-meta', text: description }),
        ]);
        const node = createEl('div', { className: 'mod-row' }, [
            icon(shaders ? 'settings' : 'palette'), info, action,
        ]);
        list.appendChild(node);
        return node;
    }

    function button(text, action) {
        const btn = createEl('button', { className: 'secondary-btn', text });
        btn.onclick = async () => {
            btn.disabled = true;
            await run(action);
            btn.disabled = false;
        };
        return btn;
    }

    function filter() {
        request++;
        back.className = 'secondary-btn hidden';
        const query = input.value.trim().toLowerCase();
        const matches = installed.filter(p => p.displayName.toLowerCase().includes(query));
        count.textContent = matches.length + ' de ' + installed.length + ' instalados';
        list.replaceChildren();
        if (!matches.length) message(query ? 'Sin coincidencias locales.' : 'Buscá en Modrinth o importá un ZIP.');
        for (const pack of matches) {
            const { filename, enabled, displayName } = pack;
            const toggle = button(enabled ? 'Deshabilitar' : 'Habilitar', () =>
                change('toggle_resource_pack', { filename, enable: !enabled }));
            const node = row(displayName, pack.sizeKb + ' KB · ' + (enabled ? 'Disponible' : 'Deshabilitado'), toggle);
            node.appendChild(button('Quitar', async () => {
                if (await showConfirm('¿Eliminar ' + filename + ' de esta instancia?')) {
                    await change('remove_content', { filename });
                }
            }));
        }
    }

    async function browse() {
        if (!mcVersion) return showAlert('No se pudo identificar la versión de Minecraft.');
        const id = ++request;
        back.className = 'secondary-btn';
        count.textContent = '';
        message('Buscando para Minecraft ' + mcVersion + '…');
        try {
            const { hits } = await invoke('search_content', { kind, query: input.value.trim(), mcVersion });
            if (current !== generation || request !== id) return;
            list.replaceChildren();
            if (!hits.length) message('No se encontraron proyectos compatibles.');
            for (const hit of hits) {
                row(hit.title, hit.author, button('Instalar', () =>
                    change('install_content', { projectId: hit.project_id, mcVersion })));
            }
        } catch (error) {
            if (current === generation && request === id) message(String(error));
        }
    }

    input.value = '';
    list.replaceChildren(...placeholders(4));
    for (const id of ['import', 'folder', 'browse', 'back']) el(id).onclick = null;
    input.oninput = input.onkeydown = null;
    try {
        instanceDir = await getInstanceDir(profileId);
        installed = await invoke('list_resource_packs', { instanceDir, kind });
        if (current !== generation) return;
        input.oninput = filter;
        input.onkeydown = e => { if (e.key === 'Enter') browse(); };
        el('browse').onclick = browse;
        back.onclick = () => { input.value = ''; filter(); };
        el('folder').onclick = () => run(() => invoke('open_folder', {
            path: instanceDir + (shaders ? '/shaderpacks' : '/resourcepacks'),
        }));
        el('import').onclick = () => run(() => change('import_content'));
        filter();
    } catch (error) {
        if (current === generation) message('No se pudo leer la carpeta. ' + error);
    }
}
