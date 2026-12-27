import { getInstanceDir } from '../../core/state.js';
import { invoke, listen } from '../../core/tauri.js';
import { createEl } from '../../core/domSafety.js';

const field = name => document.getElementById('pack-' + name);

export function packDependencies(profile) {
    const mc = profile.mc_version;
    const deps = { minecraft: mc };
    const loader = (profile.loader_name || 'vanilla').toLowerCase();
    if (loader === 'vanilla') return deps;
    let version = profile.loader_version;
    if (!version) throw new Error('Falta la versión del cargador de esta instancia.');
    if (loader === 'forge' && version.startsWith(mc + '-')) {
        version = version.slice(mc.length + 1).split('-')[0];
    }
    deps[loader === 'fabric' ? 'fabric-loader' : loader] = version;
    return deps;
}

let generation = 0;

export async function openPackExport(id, profile) {
    const current = ++generation;
    const modal = field('modal');
    field("version").value = "1.0.0";
    const list = field('files');
    const message = field('message');
    const save = field('save');
    const progress = field('progress');
    const folder = field('folder');
    folder.classList.add('hidden');
    folder.onclick = async () => {
        try { await invoke('open_export_folder'); }
        catch (error) { message.textContent = String(error); }
    };
    const cancel = field('cancel');
    const name = field('name');
    const lookup = field('lookup');
    const embed = field('embed');
    list.replaceChildren();
    name.value = profile.title || id;
    lookup.checked = true;
    embed.checked = false;
    save.disabled = true;
    cancel.onclick = () => { generation++; modal.classList.add('hidden'); };
    message.textContent = 'Leyendo archivos…';
    modal.classList.remove('hidden');
    name.focus();
    try {
        const dependencies = packDependencies(profile);
        const instanceDir = await getInstanceDir(id);
        const paths = await invoke('preview_pack', { instanceDir });
        if (current !== generation) return;
        const choices = paths.map(path => {
            const include = createEl('input', { attrs: { type: 'checkbox' } });
            include.checked = !path.startsWith('config/');
            const label = createEl('label', {}, [include, createEl('span', { text: path })]);
            const row = createEl('div', { className: 'pack-entry' }, [label]);
            const client = createEl('input', { attrs: { type: 'checkbox' } });
            let url;
            if (path.startsWith('mods/')) {
                url = createEl('input', { attrs: { type: 'url', placeholder: 'Enlace público al JAR (opcional)', 'aria-label': 'Enlace de descarga para ' + path } });
                row.appendChild(url);
                row.appendChild(createEl('label', {}, [client, createEl('span', { text: 'Solo cliente' })]));
            }
            list.appendChild(row);
            return { path, include, client, url };
        });
        message.textContent = paths.length ? '' : 'Se exportarán Minecraft y el cargador seleccionado.';
        save.disabled = false;
        save.onclick = async () => {
            save.disabled = cancel.disabled = true;
            folder.classList.add('hidden');
            progress.classList.remove('hidden');
            message.textContent = 'Elegí dónde guardar el modpack…';
            let unlisten;
            const selected = choices.filter(c => c.include.checked);
            const selection = {
                dependencies, name: name.value.trim(), version: field("version").value.trim(), lookup: lookup.checked, embed: embed.checked,
                urls: Object.fromEntries(selected.filter(c => c.url?.value.trim()).map(c => [c.path, c.url.value.trim()])),
                paths: selected.map(c => c.path), client: selected.filter(c => c.client.checked).map(c => c.path),
            };
            try {
                unlisten = await listen('pack-export-stage', ({ payload }) => {
                    if (generation === current) message.textContent = payload;
                });
                const result = await invoke('export_pack', { instanceDir, selection });
                if (current !== generation) return;
                folder.classList.toggle('hidden', !result);
                message.textContent = result ? [
                    `✓ ${result.filename || 'Modpack guardado'} · ${result.total} archivos · ${result.total - result.linked} incluidos · ${result.linked} enlazados`,
                    'Para compartirlo por código, abrí Publicar → Compartir un .mrpack en el Manager.',
                    result.embedded.length ? 'Sin ficha de Modrinth — ' + result.embedded.join(', ') : '',
                    result.missing.length ? 'Revisá las dependencias pendientes — ' + result.missing.join(', ') : '',
                ].filter(Boolean).join('\n') : 'Exportación cancelada.';
            } catch (error) {
                message.textContent = String(error);
            } finally {
                unlisten?.();
                progress.classList.add('hidden');
                save.disabled = cancel.disabled = false;
            }
        };
    } catch (error) {
        if (generation === current) message.textContent = String(error);
    }
}
