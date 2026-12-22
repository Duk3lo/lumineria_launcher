import { invoke, openExternal } from '../../core/tauri.js';
import { getInstanceDir, getProfiles, listMods } from '../../core/state.js';
import { getInstanceState } from '../../core/instanceState.js';
import { createEl } from '../../core/domSafety.js';
import { showAlert, showConfirm } from '../../ui/dialogs.js';

const field = id => document.getElementById('batch-' + id);
const editable = p => p && !p.is_official && !p.is_local && !p.packwiz_url;
const idle = id => getInstanceState(id).phase === 'idle';

export function destinations(profiles, id, folder) {
    const source = profiles[id];
    return Object.entries(profiles).filter(([key, p]) => key !== id && editable(p) && idle(key)
        && p.mc_version === source.mc_version && (folder !== 'mods' || p.loader_name === source.loader_name));
}

async function selectFiles(id, folder, refresh) {
    if (!idle(id)) throw new Error('Cerrá el juego y esperá a que termine la preparación.');
    const files = folder === 'mods' ? await listMods(id) : await invoke('list_resource_packs', {
        instanceDir: await getInstanceDir(id), kind: folder === 'shaderpacks' ? 'shaders' : 'resourcepacks',
    });
    if (!files.length) return showAlert('Todavía no hay archivos en esta categoría.');
    const modal = field('modal');
    const input = field('filter');
    const list = field('list');
    const target = field('target');
    const actions = [...modal.querySelectorAll('[data-action]')];
    const selected = new Set();
    const choices = destinations(getProfiles(), id, folder);
    target.replaceChildren(createEl('option', { text: choices.length ? 'Elegí otra instancia' : 'Sin destinos compatibles', attrs: { value: '' } }),
        ...choices.map(([key, p]) => createEl('option', { text: p.title || key, attrs: { value: key } })));
    let visible = [];
    function count() {
        const hidden = selected.size - visible.filter(name => selected.has(name)).length;
        field('count').textContent = `${selected.size} seleccionados · ${hidden} ocultos por el filtro`;
        for (const btn of actions) btn.disabled = !selected.size || (btn.dataset.action === 'copy' && !target.value);
    }
    function render() {
        visible = files.map(f => f.filename).filter(f => f.toLowerCase().includes(input.value.trim().toLowerCase()));
        list.replaceChildren(...visible.map(name => {
            const checkbox = createEl('input', { attrs: { type: 'checkbox' } });
            checkbox.checked = selected.has(name);
            checkbox.onchange = () => {
                if (checkbox.checked) selected.add(name);
                else selected.delete(name);
                count();
            };
            return createEl('div', { className: 'pack-entry' }, [
                createEl('label', {}, [checkbox, createEl('span', { text: name })]),
            ]);
        }));
        count();
    }
    input.value = '';
    input.oninput = render;
    target.onchange = count;
    field('all').onclick = () => { for (const name of visible) selected.add(name); render(); };
    field('none').onclick = () => { selected.clear(); render(); };
    field('close').onclick = () => modal.classList.add('hidden');
    for (const btn of actions) btn.onclick = async () => {
        const names = [...selected];
        const action = btn.dataset.action;
        const dest = action === 'copy' ? target.value : null;
        if (action === 'remove' && !await showConfirm('Se eliminarán estos archivos, incluidos los ocultos por el filtro.\n' + names.join('\n'), '¿Eliminar ' + names.length + ' archivos?')) return;
        if (!idle(id) || (dest && !idle(dest))) return showAlert('Hay una instancia en uso.');
        const controls = [...modal.querySelectorAll('button, input, select')];
        controls.forEach(c => { c.disabled = true; });
        try {
            const errors = await invoke('batch_content', { id, folder, names, action, target: dest });
            modal.classList.add('hidden');
            await refresh(folder);
            await showAlert([`Completados: ${names.length - errors.length} de ${names.length}`, ...errors].join('\n'));
        } catch (error) {
            await showAlert(String(error));
        } finally {
            controls.forEach(c => { c.disabled = false; });
            count();
        }
    };
    render();
    modal.classList.remove('hidden');
    input.focus();
}

export function configureBatch(id, profile, refresh) {
    for (const button of document.querySelectorAll('[data-batch]')) {
        button.classList.toggle('hidden', !editable(profile));
        button.onclick = () => selectFiles(id, button.dataset.batch, refresh).catch(e => showAlert(String(e)));
    }
    const jar = document.getElementById('import-jar');
    jar.disabled = !editable(profile);
    document.getElementById('jar-hint').textContent = `Elegí un mod de confianza para ${profile?.loader_name} ${profile?.mc_version}.`;
    document.getElementById('browse-curse').onclick = () => {
        const query = document.getElementById('modbrowser-search-input').value.trim();
        openExternal('https://www.curseforge.com/minecraft/search?class=mc-mods&search=' + encodeURIComponent(query))
            .catch(() => showAlert('No se pudo abrir CurseForge.'));
    };
    jar.onclick = async () => {
        if (!idle(id)) return showAlert('La instancia está en uso.');
        try {
            if (await invoke('import_jar', { id })) {
                await refresh('mods');
                await showAlert('Mod importado. Verificá la versión de Minecraft y sus dependencias antes de jugar.');
            }
        } catch (e) { await showAlert(String(e)); }
    };
}
