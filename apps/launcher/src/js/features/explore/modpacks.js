import { validInvitation } from './invitation.js';
// Sección «Modpacks de Modrinth» de Explorar. La descarga y extracción viven en Rust
// (instance/modpack.rs); aquí se busca y se crea el perfil como en las instancias propias.
import { placeholders } from '../../ui/loading.js';
import { getProfiles, saveProfileToDisk, deleteProfileFromDisk } from '../../core/state.js';
import { invoke, listen } from '../../core/tauri.js';
import { updateStatus } from '../../ui/ui.js';
import { showAlert } from '../../ui/dialogs.js';
import { createEl, createSafeImage } from '../../core/domSafety.js';
import { loaderProfileFields } from '../../core/loaderVersions.js';
import { getRecommendedJava } from '../instances/launcher.js';
import { LOADER_DISPLAY_NAMES } from '../instances/creator.js';
import { formatDownloads } from '../instances/modBrowser.js';

const PAGE_SIZE = 12; // el mismo que usa `modrinth_search_modpacks`
const $ = (id) => document.getElementById(id);

let query = '';
let page = 0;
let generation = 0;
// projectId -> { instanceId, text }: sobrevive a que se repinte la rejilla.
const installing = new Map();

let importing;
async function importPack(invitation = null) {
    if (importing) return;
    const status = $('import-status');
    if (invitation !== null && !validInvitation(invitation)) {
        status.textContent = 'Revisá el código LUM de tres grupos de ocho caracteres.';
        return;
    }
    status.textContent = invitation ? 'Canjeando el código…' : 'Elegí un archivo para revisarlo…';
    status.setAttribute('aria-busy', 'true');
    for (const id of ['choose-new', 'choose-code', 'choose-file', 'invite-paste', 'invite-key']) $(id).disabled = true;
    const button = $('btn-import-pack');
    const instanceId = 'import-' + Date.now();
    importing = instanceId;
    $('invite-install').disabled = true;
    button.disabled = true;
    button.textContent = 'Importando…';
    let installed = false;
    try {
        const pack = await invoke('import_modpack', { instanceId, invitation });
        installed = true;
        $('invite-key').value = '';
        await saveProfileToDisk(instanceId, await buildProfile({}, pack));
        $('new-instance-modal').classList.add('hidden');
        $('btn-my-instances').click();
        updateStatus('Modpack importado.');
    } catch (error) {
        if (installed) {
            try { await deleteProfileFromDisk(instanceId); }
            catch { updateStatus('No se pudo limpiar la instancia incompleta.'); }
        }
        if (error.kind !== 'cancelled') await showAlert(String(error));
    } finally {
        $('invite-install').disabled = false;
        button.disabled = false;
        importing = null;
        status.textContent = '';
        status.removeAttribute('aria-busy');
        for (const id of ['choose-new', 'choose-code', 'choose-file', 'invite-paste', 'invite-key']) $(id).disabled = false;
        button.textContent = 'Elegir .mrpack, .skpack o ZIP';
    }
}

export function initModpacks() {
    $('btn-import-pack').addEventListener('click', () => importPack());
    const key = $('invite-key');
    const modes = ['new', 'file', 'code'];
    for (const mode of modes) {
        $('choose-' + mode).onclick = () => {
            for (const id of modes) {
                $('choose-' + id).setAttribute('aria-pressed', String(id === mode));
                $('import-' + id).classList.toggle('hidden', id !== mode);
            }
            $('import-status').textContent = '';
            if (mode === 'code') key.focus();
            if (mode === 'new') $('new-instance-name').focus();
        };
    }
    $('invite-paste').onclick = async () => {
        try { key.value = (await navigator.clipboard.readText()).trim().toUpperCase(); }
        catch { $('import-status').textContent = 'Pegá el código con Ctrl+V o ⌘V.'; }
        key.focus();
    };
    key.onkeydown = event => {
        if (event.key === 'Enter') { event.preventDefault(); $('invite-install').click(); }
    };
    $('invite-install').onclick = () => importPack(key.value.trim().toUpperCase());
    $('modpack-search-form').addEventListener('submit', (e) => {
        e.preventDefault();
        query = $('modpack-search').value.trim();
        page = 0;
        loadModpacks();
    });
    $('modpack-prev').addEventListener('click', () => { page -= 1; loadModpacks(); });
    $('modpack-next').addEventListener('click', () => { page += 1; loadModpacks(); });
    listen('modpack-progress', ({ payload }) => {
        if (importing && importing === payload.instanceId) $('import-status').textContent = `Instalando archivos · ${payload.done} de ${payload.total}`;
        for (const [projectId, state] of installing) {
            if (state.instanceId !== payload.instanceId) continue;
            state.text = `Instalando... ${payload.done}/${payload.total}`;
            paintButtons(projectId);
        }
    });
}

function setStatus(message) {
    $('modpack-status').textContent = message;
    $('modpack-status').classList.toggle('hidden', !message);
}

export async function loadModpacks() {
    const current = ++generation;
    $('modpack-prev').disabled = true;
    $('modpack-next').disabled = true;
    if (!$('modpack-grid').childElementCount) $('modpack-grid').replaceChildren(...placeholders(6, 'tile'));
    setStatus('Buscando en Modrinth...');
    try {
        const result = await invoke('modrinth_search_modpacks', { query, offset: page * PAGE_SIZE });
        if (current !== generation) return;
        $('modpack-grid').replaceChildren(...result.hits.map(buildCard));
        setStatus(result.hits.length ? '' : 'No se encontraron modpacks.');
        const pages = Math.max(1, Math.ceil(result.total_hits / PAGE_SIZE));
        $('modpack-page').textContent = `Página ${page + 1} de ${pages}`;
        $('modpack-prev').disabled = page === 0;
        $('modpack-next').disabled = page + 1 >= pages;
    } catch (e) {
        if (current !== generation) return;
        if ($('modpack-grid').querySelector('.loading-tile')) $('modpack-grid').replaceChildren();
        $('modpack-page').textContent = '';
        $('modpack-prev').disabled = page === 0;
        setStatus(`No se pudieron cargar los modpacks: ${e}`);
    }
}

const isInstalled = (projectId) =>
    Object.values(getProfiles()).some((p) => p.modrinth_project_id === projectId);

function paintButton(button, projectId) {
    const state = installing.get(projectId);
    const installed = !state && isInstalled(projectId);
    button.disabled = !!state || installed;
    button.textContent = state ? state.text : installed ? 'Instalado' : 'Instalar';
}

function paintButtons(projectId) {
    for (const button of $('modpack-grid').querySelectorAll('button')) {
        if (button.dataset.projectId === projectId) paintButton(button, projectId);
    }
}

function buildCard(hit) {
    const button = createEl('button', {
        className: 'primary-btn mod-install-btn',
        attrs: { type: 'button', 'data-project-id': hit.project_id },
    });
    paintButton(button, hit.project_id);
    button.addEventListener('click', () => install(hit));

    return createEl('article', { className: 'mod-card' }, [
        createEl('div', { className: 'mod-card-head' }, [
            createEl('div', { className: 'mod-card-icon' }, [createSafeImage(hit.icon_url || 'assets/logo.png')]),
            createEl('div', { className: 'mod-card-title-block' }, [
                createEl('h4', { className: 'mod-card-title', text: hit.title, attrs: { title: hit.title } }),
                createEl('span', { className: 'mod-card-author', text: hit.author ? `por ${hit.author}` : '' }),
            ]),
        ]),
        createEl('p', { className: 'mod-card-desc', text: hit.description }),
        createEl('div', { className: 'mod-card-foot' }, [
            createEl('span', { className: 'mod-card-downloads', text: `${formatDownloads(hit.downloads)} descargas` }),
            button,
        ]),
    ]);
}

// Forge publica algunas builds antiguas como `<mc>-<forge>-<mc>`: se busca el id real.
async function fullForgeVersion(mcVersion, forge) {
    const builds = (await invoke('fetch_forge_versions'))[mcVersion] || [];
    const wanted = `${mcVersion}-${forge}`;
    const full = builds.find((v) => v === wanted) || builds.find((v) => v.startsWith(`${wanted}-`));
    if (!full) throw new Error(`No existe Forge ${forge} para Minecraft ${mcVersion}.`);
    return full;
}

async function buildProfile(hit, pack) {
    const loaderVersion = pack.loader === 'forge'
        ? await fullForgeVersion(pack.mcVersion, pack.loaderVersion)
        : pack.loaderVersion;
    return {
        title: hit.title || pack.title,
        mc_version: pack.mcVersion,
        loader_name: LOADER_DISPLAY_NAMES[pack.loader],
        image: hit.icon_url || 'assets/logo.png',
        is_official: false,
        modrinth_project_id: hit.project_id,
        java_auto: true,
        java_version: await getRecommendedJava(pack.mcVersion),
        ...loaderProfileFields(pack.loader, pack.mcVersion, loaderVersion),
    };
}

async function install(hit) {
    const projectId = hit.project_id;
    if (installing.has(projectId)) return;
    const instanceId = `modrinth-${projectId}-${Date.now()}`;
    installing.set(projectId, { instanceId, text: 'Instalando...' });
    paintButtons(projectId);
    updateStatus(`Instalando ${hit.title}...`);
    let downloaded = false;
    try {
        const pack = await invoke('install_modrinth_modpack', { projectId, instanceId });
        downloaded = true;
        await saveProfileToDisk(instanceId, await buildProfile(hit, pack));
        updateStatus(`¡${hit.title} instalado!`);
        document.getElementById('btn-my-instances').click();
    } catch (e) {
        // Sin perfil la carpeta quedaría huérfana: se borra.
        if (downloaded) await deleteProfileFromDisk(instanceId).catch(console.warn);
        updateStatus(`No se pudo instalar ${hit.title}.`);
        await showAlert(`No se pudo instalar «${hit.title}»: ${e.message || e}`);
    } finally {
        installing.delete(projectId);
        paintButtons(projectId);
    }
}
