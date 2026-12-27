// Vista "Mi estudio": marca que ven los jugadores en el launcher, con vista previa.
import { initOrganization } from './studioOrganization.js';
import { invoke } from '../core/tauri.js';
import { EVENTS, on } from '../core/events.js';
import { serversStore } from '../core/appState.js';
import { setOptions } from '../utils/dom.js';
import { toastError, toastWarning } from './toast.js';
import { readFileAsBase64 } from '../utils/readFile.js';
// Copiado del launcher por build.rs.
import { applyBrand } from '../../launcher-preview/js/features/play/brand.js';

const MAIN_VIEWS = ['view-connection', 'view-grid', 'view-server-detail', 'view-trash', 'view-publish-settings'];
const DEFAULT_ACCENT = '#7c3aed';
const DEFAULT_BACKGROUND = '#0a0a12';
const MAX_IMAGE_BYTES = 2 * 1024 * 1024;

const el = (id) => document.getElementById(id);
let logo = null;      // logo nuevo sin publicar: { filename, data_base64 }
let logoUrl = '';     // lo que se ve en la vista previa
let savedRepo = '';
let cover = null;     // portada nueva sin publicar
let coverUrl = '';
let removeCover = false;
let scope = '';       // pack cuya marca se edita; vacío = la general

const packs = () => serversStore.get().filter(server => server.has_pack);

/** Deja la página del launcher como se ve con un pack destacado, sin ejecutar sus scripts. */
function fillSample(doc) {
    doc.getElementById('play-loading').classList.add('hidden');
    doc.getElementById('play-card').classList.remove('hidden');
    const texts = {
        'play-title': packs().find(pack => pack.id === scope)?.display_name || 'Tu pack destacado', 'play-version': '1.21.1', 'play-loader': 'Fabric',
        'play-state': 'Todo al día y listo para jugar.', 'play-main-btn': 'Jugar', 'play-refresh-btn': 'Actualizar',
    };
    Object.entries(texts).forEach(([id, text]) => { doc.getElementById(id).textContent = text; });
}

function renderPreview() {
    const doc = el('st-frame').contentDocument;
    if (!doc?.getElementById('play-card')) return; // aún cargando
    fillSample(doc);
    applyBrand(doc, {
        name: el('st-name').value.trim() || 'Tu estudio',
        tagline: el('st-tagline').value.trim() || 'Tu frase aquí',
        accent: el('st-accent').value,
        background: el('st-background').value,
        logo: logoUrl,
        cover: coverUrl,
    });
}

/** Evento `studio` del agente: lo publicado hasta ahora. */
export function applyStudio({ id, inherited, studio }) {
    if ((id || '') !== scope) return; // respuesta de otro pack
    el('st-scope-state').textContent = !scope ? 'La ven los packs que no tienen marca propia.'
        : inherited ? 'Este pack usa la marca general. Cambiá lo que quieras y guardá para darle la suya.'
            : 'Este pack tiene su propia marca. Se ve en el launcher cuando es el destacado.';
    el('btn-st-inherit').classList.toggle('hidden', !scope || Boolean(inherited));
    el('st-name').value = studio?.name || '';
    el('st-tagline').value = studio?.tagline || '';
    el('st-accent').value = studio?.accent || DEFAULT_ACCENT;
    el('st-logo-state').textContent = studio?.logo ? 'Hay un logo publicado. Elige otro solo si quieres cambiarlo.' : '';
    el('st-background').value = studio?.background || DEFAULT_BACKGROUND;
    el('st-cover-state').textContent = studio?.cover ? 'Hay una portada publicada.' : '';
    cover = null;
    coverUrl = studio?.cover || '';
    removeCover = false;
    el('st-cover').value = '';
    logo = null;
    logoUrl = studio?.logo || '';
    el('st-logo').value = '';
    renderPreview();
}

/** Lee el archivo elegido; `null` si no hay o pesa demasiado. */
async function pickImage(inputId) {
    const file = el(inputId).files[0];
    if (!file) return null;
    if (file.size > MAX_IMAGE_BYTES) {
        toastWarning('La imagen no puede pasar de 2 MB');
        el(inputId).value = '';
        return null;
    }
    const data = await readFileAsBase64(file);
    return { upload: { filename: file.name, data_base64: data }, url: `data:${file.type};base64,${data}` };
}

async function onLogo() {
    const picked = await pickImage('st-logo');
    if (!picked) return;
    logo = picked.upload;
    logoUrl = picked.url;
    renderPreview();
}

async function onCover() {
    const picked = await pickImage('st-cover');
    if (!picked) return;
    cover = picked.upload;
    coverUrl = picked.url;
    removeCover = false;
    renderPreview();
}

function onRemoveCover() {
    cover = null;
    coverUrl = '';
    removeCover = true;
    el('st-cover').value = '';
    el('st-cover-state').textContent = 'La portada se quitará al publicar.';
    renderPreview();
}

async function publish() {
    const name = el('st-name').value.trim();
    if (!name) return toastWarning('Escribe el nombre del estudio');
    const studio = { name, tagline: el('st-tagline').value.trim(), accent: el('st-accent').value,
        background: el('st-background').value, cover: removeCover ? '-' : '' };
    try {
        await invoke('set_studio_remote', { id: scope || null, studio, logo, cover });
    } catch (e) {
        toastError(e, 'No se pudo publicar el estudio');
    }
}

async function copyCode() {
    if (!savedRepo) return toastWarning('Configura primero el destino en Publicación');
    try {
        await navigator.clipboard.writeText(savedRepo);
    } catch (e) {
        toastError(e, 'No se pudo copiar');
    }
    el('st-code').textContent = savedRepo;
}

/** Recuerda el destino publicado para poder mostrar el código del estudio. */
export function applyStudioDestination(cfg) {
    savedRepo = cfg.github_repo || (cfg.domain?.startsWith('https://') ? cfg.domain : '');
    el('st-code').textContent = savedRepo || 'Se configura en Publicación';
}

/** Elige la marca general (vacío) o la de un pack y pide sus datos. */
async function selectScope(id) {
    setOptions(el('st-scope'), [{ value: '', label: 'General (todos los modpacks)' },
        ...packs().map(pack => ({ value: pack.id, label: pack.display_name }))]);
    scope = packs().some(pack => pack.id === id) ? id : '';
    el('st-scope').value = scope;
    el('btn-st-publish').textContent = scope ? 'Guardar marca del modpack' : 'Publicar estudio';
    try {
        await invoke('get_studio_remote', { id: scope || null });
    } catch (e) {
        toastError(e, 'No se pudo leer el estudio');
    }
}

async function inherit() {
    try {
        // Un nombre vacío quita la marca del pack.
        await invoke('set_studio_remote', { id: scope, studio: { name: '' }, logo: null, cover: null });
    } catch (e) {
        toastError(e, 'No se pudo quitar la marca');
    }
}

async function open(id = '') {
    document.querySelectorAll('.game-list li').forEach((li) => li.classList.remove('active'));
    el('btn-nav-studio').classList.add('active');
    MAIN_VIEWS.forEach((id) => el(id)?.classList.add('hidden'));
    el('view-studio').classList.remove('hidden');
    try {
        await invoke('get_publish_config_remote');
    } catch (e) {
        toastError(e, 'No se pudo leer el estudio');
    }
    await selectScope(id);
}

export function initStudio() {
    initOrganization();
    el('btn-nav-studio').onclick = () => open();
    on(EVENTS.OPEN_STUDIO, open);
    el('st-scope').onchange = () => selectScope(el('st-scope').value);
    el('btn-st-inherit').onclick = inherit;
    // Cualquier otra entrada del menú cierra esta vista.
    document.querySelectorAll('.game-list li:not(#btn-nav-studio), #btn-new-server').forEach((li) => {
        li.addEventListener('click', () => {
            el('view-studio').classList.add('hidden');
            el('btn-nav-studio').classList.remove('active');
        });
    });
    ['st-name', 'st-tagline', 'st-accent', 'st-background'].forEach((id) => el(id).addEventListener('input', renderPreview));
    el('st-logo').addEventListener('change', onLogo);
    el('st-frame').addEventListener('load', renderPreview);
    new ResizeObserver(([entry]) => {
        el('st-preview').style.setProperty('--st-scale', entry.contentRect.width / 1280);
    }).observe(el('st-preview'));
    el('st-cover').addEventListener('change', onCover);
    el('btn-st-cover-remove').onclick = onRemoveCover;
    el('btn-st-zoom').onclick = () => {
        const wide = el('st-layout').classList.toggle('st-wide');
        el('btn-st-zoom').setAttribute('aria-pressed', String(wide));
        el('btn-st-zoom').textContent = wide ? 'Ver más pequeña' : 'Ver en grande';
    };
    el('btn-st-publish').onclick = publish;
    el('btn-st-copy').onclick = copyCode;
    el('st-accent').value = DEFAULT_ACCENT;
    el('st-background').value = DEFAULT_BACKGROUND;
    renderPreview();
}
