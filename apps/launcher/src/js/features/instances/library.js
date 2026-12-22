import { invoke } from '../../core/tauri.js';

const el = id => document.getElementById('library-' + id);
let generation = 0;

export function configureLibrary(id, enabled) {
    el('open').classList.toggle('hidden', !enabled);
    el('open').onclick = () => openLibrary(id);
}

function openLibrary(id) {
    const dialog = document.getElementById('instance-library');
    const revision = ++generation;
    const valid = () => revision === generation && dialog.open;
    const world = el('world');
    const copies = el('copies');
    const images = el('images');
    const key = 'lumineria.notes.' + id;
    const message = text => { if (valid()) el('feedback').textContent = String(text); };
    const run = (action, name, pack) => invoke('instance_library', { id, task:{action, name, pack} });
    dialog.showModal();
    el('note').value = localStorage.getItem(key) || '';
    el('save').onclick = () => {
        try { localStorage.setItem(key, el('note').value); message('Notas guardadas en este dispositivo.'); }
        catch { message('No se pudieron guardar las notas.'); }
    };
    function options(select, list, empty) {
        const previous = select.value;
        select.replaceChildren(...list.map(name => new Option(name, name)));
        if (list.includes(previous)) select.value = previous;
        if (!list.length) select.add(new Option(empty,''));
        select.disabled = !list.length;
    }
    async function packs() {
        el('packs').replaceChildren();
        const selected = world.value;
        if (!selected) return;
        const files = await run('packs',selected);
        if (!valid() || world.value !== selected) return;
        for (const file of files) {
            const button = document.createElement('button');
            button.className = 'secondary-btn';
            button.textContent = (file.endsWith('.disabled') ? 'Activar ' : 'Desactivar ') + file.replace(/\.disabled$/,'');
            button.onclick = () => run('toggle',selected,file).then(packs).catch(message);
            el('packs').append(button);
        }
    }
    async function image() {
        const selected = images.value;
        const photo = el('photo');
        photo.hidden = true;
        if (!selected) return;
        const bytes = await run('screenshot', selected);
        if (!valid() || images.value !== selected) return;
        const reader = new FileReader();
        reader.onerror = () => message('No se pudo mostrar la captura.');
        reader.onload = () => {
            if (valid() && images.value === selected) { photo.src = reader.result; photo.hidden = false; }
        };
        reader.readAsDataURL(new Blob([new Uint8Array(bytes)], { type:'image/png' }));
    }
    async function refresh() {
        const result = await run('list');
        if (!valid()) return;
        options(world,result.worlds,'Sin mundos');
        options(copies,result.backups,'Sin copias');
        options(images,result.photos.reverse(),'Sin capturas');
        el('backup').disabled = el('add').disabled = world.disabled;
        el('restore').disabled = copies.disabled;
        await Promise.all([packs(), image()]);
    }
    world.onchange = () => packs().catch(message);
    images.onchange = () => image().catch(message);
    el('add').onclick = () => invoke('add_datapack',{id,name:world.value}).then(packs).catch(message);
    for (const action of ['backup','restore']) {
        el(action).onclick = async () => {
            message('Copiando archivos…');
            el(action).disabled = true;
            try {
                const name = await run(action, action === 'backup' ? world.value : copies.value);
                if (!valid()) return;
                message('Copia creada · ' + name);
                await refresh();
            } catch (e) { message(e); if (valid()) el(action).disabled = false; }
        };
    }
    for (const select of [world, copies, images]) select.replaceChildren();
    for (const button of ['backup','add','restore']) el(button).disabled = true;
    el('photo').hidden = true;
    el('packs').replaceChildren();
    message('Cerrá el juego antes de cambiar los mundos. Restaurar conserva el original.');
    refresh().catch(message);
}
