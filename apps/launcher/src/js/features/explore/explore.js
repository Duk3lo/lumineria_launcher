import { placeholders } from '../../ui/loading.js';
import { getProfiles, saveProfileToDisk, getBaseDirectory } from '../../core/state.js';
import { invoke } from '../../core/tauri.js';
import { drawProfiles, updateStatus } from '../../ui/ui.js';
import { showAlert } from '../../ui/dialogs.js';
import { createSafeImage } from '../../core/domSafety.js';
import { resolveRemoteEntry, resetLoaderVersionsCache } from '../../core/loaderVersions.js';
import { icon } from '../../core/icons.js';
import { initModpacks, loadModpacks } from './modpacks.js';

function buildModpackCard(db_id, pack, isInstalled) {
    const imageUrl = pack.image || 'assets/logo.png';

    const card = document.createElement('div');
    card.className = 'profile-card';

    const bg = document.createElement('div');
    bg.className = 'profile-card-bg';
    bg.appendChild(createSafeImage(imageUrl, { className: 'profile-card-img' }));

    const content = document.createElement('div');
    content.className = 'profile-content';

    const h3 = document.createElement('h3');
    h3.className = 'profile-title';
    h3.textContent = pack.title;
    h3.setAttribute('title', pack.title);

    const badges = document.createElement('div');
    badges.className = 'profile-badges';
    const loaderBadge = document.createElement('span');
    loaderBadge.className = 'badge loader';
    loaderBadge.textContent = pack.loader_name;
    const versionBadge = document.createElement('span');
    versionBadge.className = 'badge version';
    versionBadge.textContent = pack.mc_version;
    versionBadge.setAttribute('title', pack.mc_version);
    badges.append(loaderBadge, versionBadge);

    const actions = document.createElement('div');
    actions.className = 'profile-actions';
    actions.style.marginTop = 'auto';
    actions.style.paddingTop = '15px';

    const installBtn = document.createElement('button');
    installBtn.className = 'primary-btn btn-install-modpack';
    installBtn.style.width = '100%';
    installBtn.style.borderRadius = '8px';
    installBtn.style.padding = '10px';
    installBtn.disabled = isInstalled;
    installBtn.replaceChildren(...(isInstalled ? [icon('check'), ' Instalado'] : [icon('download'), ' Instalar Cliente']));
    actions.appendChild(installBtn);

    content.append(h3, badges, actions);
    card.append(bg, content);

    if (!isInstalled) {
        installBtn.addEventListener('click', async () => {
            installBtn.textContent = "Instalando...";
            installBtn.disabled = true;
            try {
                const resolvedPack = await resolveRemoteEntry(pack);
                await saveProfileToDisk(db_id, { ...resolvedPack, is_official: true });
                updateStatus(`¡${pack.title} añadido correctamente!`);
                document.getElementById('btn-my-instances').click();
            } catch (e) {
                installBtn.replaceChildren(icon('download'), ' Instalar Cliente');
                installBtn.disabled = false;
                await showAlert('No se pudo determinar la versión a instalar: ' + e.message);
            }
        });
    }

    return card;
}

export function initExplore() {
    initModpacks();
    document.getElementById('btn-refresh-explore')?.addEventListener('click', () => {
        loadExploreModpacks();
    });

    const modal = document.getElementById('server-url-modal');
    const input = document.getElementById('server-url-input');

    document.getElementById('btn-change-server')?.addEventListener('click', async () => {
        const baseDir = await getBaseDirectory();
        const config = await invoke('load_launcher_config', { baseDir });
        input.value = config.api_url || '';
        modal.classList.remove('hidden');
    });

    document.getElementById('server-url-close')?.addEventListener('click', () => {
        modal.classList.add('hidden');
    });

    document.getElementById('server-url-save-btn')?.addEventListener('click', async () => {
        const url = input.value.trim();
        if (!url) { await showAlert('Ingresá una URL válida.'); return; }
        const baseDir = await getBaseDirectory();
        await invoke('save_launcher_config', { baseDir, apiUrl: url });
        modal.classList.add('hidden');
        loadExploreModpacks();
    });
}

let revision = 0;
export async function loadExploreModpacks() {
    const request = ++revision;
    resetLoaderVersionsCache();
    loadModpacks(); // en paralelo: no espera al catálogo oficial
    const exploreGrid = document.getElementById('explore-grid');
    exploreGrid.setAttribute('aria-busy', 'true');
    if (!exploreGrid.childElementCount || exploreGrid.querySelector('.mods-empty-state')) {
        exploreGrid.replaceChildren(...placeholders(3, 'tile'));
    }
    try {
        const baseDir = await getBaseDirectory();
        const databaseModpacks = await invoke('fetch_official_modpacks', { baseDir });

        if (request !== revision) return;
        exploreGrid.textContent = '';

        if (!databaseModpacks || Object.keys(databaseModpacks).length === 0) {
            const emptyMsg = document.createElement('p');
            emptyMsg.className = 'mods-empty-state';
            emptyMsg.textContent = 'No hay modpacks disponibles actualmente.';
            exploreGrid.appendChild(emptyMsg);
            return;
        }

        const fragment = document.createDocumentFragment();
        Object.keys(databaseModpacks).forEach(db_id => {
            const pack = databaseModpacks[db_id];
            const isInstalled = getProfiles()[db_id] !== undefined;
            fragment.appendChild(buildModpackCard(db_id, pack, isInstalled));
        });
        exploreGrid.replaceChildren(fragment);

    } catch (error) {
        if (request !== revision) return;
        console.error("Error en explore.js:", error);
        exploreGrid.textContent = '';
        const errMsg = document.createElement('p');
        errMsg.className = 'mods-empty-state';
        errMsg.style.color = 'var(--danger)';
        errMsg.textContent = 'Error: No se pudo conectar al servidor.';
        exploreGrid.appendChild(errMsg);
    } finally {
        if (request === revision) exploreGrid.removeAttribute('aria-busy');
    }
}