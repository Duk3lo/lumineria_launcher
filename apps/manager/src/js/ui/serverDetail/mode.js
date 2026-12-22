import { invoke } from '../../core/tauri.js';
import { projectMode, modeOptions, modeLabels } from '../../features/projectMode.js';
import { showConfirm } from '../confirmModal.js';
import { toastError } from '../toast.js';

export function showProjectMode(server) {
    const box = document.getElementById('project-mode');
    const select = document.getElementById('mode-select');
    const button = document.getElementById('mode-apply');
    const help = document.getElementById('mode-help');
    const supported = box.dataset.supported === 'true';
    const mode = projectMode(server);
    const options = modeOptions(server);
    box.classList.toggle('hidden', !supported);
    for (const id of ['tab-btn-publish', 'btn-pw-publish-quick']) {
        document.getElementById(id).classList.toggle('hidden', supported && options.length > 0 && mode === 'server');
    }
    if (!supported) return;
    if (!options.length) {
        select.replaceChildren(new Option(modeLabels.server, 'server'));
        select.disabled = button.disabled = true;
        button.textContent = 'Aplicar';
        help.textContent = 'La conversión a modpack requiere Fabric, Forge o NeoForge.';
        return;
    }
    select.disabled = false;
    select.replaceChildren(...options.map(key => new Option(modeLabels[key], key)));
    select.value = mode;
    const install = server.pack_only && !server.saved_server;
    const update = () => {
        const next = select.value;
        const stopped = server.pack_only || ['stopped', 'missing'].includes(server.status);
        const missingBuild = install && !server.engine_build;
        button.disabled = next === mode || !stopped || missingBuild;
        button.textContent = next === mode ? 'Aplicar' : install ? 'Añadir servidor' :
            next === 'pack' ? 'Quitar servidor' : server.pack_only ? 'Reactivar servidor' :
            next === 'server' ? 'Guardar como servidor' : 'Habilitar modpack';
        if (!stopped) help.textContent = 'Detené el servidor antes de cambiar de modo.';
        else if (missingBuild) help.textContent = 'Falta la versión del cargador. Revisá el pack.';
        else if (next === mode) help.textContent = server.saved_server ?
            'El servidor está guardado. Elegí un modo con servidor para reactivarlo.' :
            'Elegí otro tipo para cambiar esta instancia. La publicación se gestiona por separado.';
        else if (install) help.textContent = 'Instalá el servidor aquí con la versión y el cargador del pack.';
        else if (next === 'pack') help.textContent = 'El servidor se desactivará. Se conservan mundos, ajustes y copias. Solo se comparte el contenido preparado en Packwiz.';
        else if (next === 'server') help.textContent = 'Se conservarán el pack y sus publicaciones. El servidor quedará disponible para iniciar.';
        else if (server.pack_only) help.textContent = 'Se recuperará la configuración guardada. Revisá los cambios de mods antes de iniciar.';
        else help.textContent = 'Revisá los mods de cliente y comunes en Packwiz. Los archivos sueltos del servidor no se copian ni se publica nada automáticamente.';
    };
    select.onchange = update;
    update();
    button.onclick = async () => {
        if (button.disabled) return;
        const next = select.value;
        if (install) {
            box.dispatchEvent(new CustomEvent('attach-server', { detail: server }));
            return;
        }
        if (!await showConfirm(help.textContent, server.display_name + ' · ' + modeLabels[next], { confirmLabel: button.textContent })) return;
        button.disabled = true;
        try {
            await invoke('change_project_mode', { id: server.id, mode: next, config: null });
        } catch (error) {
            toastError(error);
        } finally {
            update();
        }
    };
}
