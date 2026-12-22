import { getPublishConfigRemote, readFile, listPackwizMods } from '../../features/actions.js';
import { toastError, toastSuccess, toastWarning } from '../toast.js';
import { current } from '../../core/appState.js';
import { h } from '../../utils/dom.js';

const PUBLIC_URL_RE = /^https?:\/\//i;
const LOCAL_URL_RE = /^https?:\/\/(localhost|127\.0\.0\.1)(:|\/|$)/i;

let lastCfg = null;
let awaitingPackToml = false;
let coverUrl = null;
const LOADERS = { neoforge: 'NeoForge', forge: 'Forge', fabric: 'Fabric', quilt: 'Quilt', paper: 'Paper', folia: 'Folia', velocity: 'Velocity' };
const PACK_KEY_RE = /^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$/;

function el(id) {
    return document.getElementById(id);
}

// Solo se enlaza una URL pública; localhost no sirve para que los jugadores lleguen.
function publicModpacksUrl(domain) {
    const base = (domain || '').trim();
    if (!PUBLIC_URL_RE.test(base) || LOCAL_URL_RE.test(base)) return null;
    return `${base.replace(/\/+$/, '')}/modpacks.json`;
}

function destinationFor(cfg) {
    if (cfg.github_repo) return `GitHub Pages · ${cfg.github_repo}`;
    if (cfg.ssh_host) return `VPS por SSH · ${cfg.ssh_host}`;
    return 'Carpeta local';
}

// Rellena la tarjeta "Destino" a partir del evento publish_config del agente.
export function renderPublishDestination(cfg) {
    lastCfg = cfg;
    renderPreview();
    const textEl = el('pub-dest-text');
    // La pestaña puede no estar montada todavía: no hay nada que pintar.
    if (!textEl) return;

    textEl.textContent = destinationFor(cfg);

    const linkEl = el('pub-dest-link');
    const url = publicModpacksUrl(cfg.domain);
    if (linkEl) {
        if (url) {
            linkEl.href = url;
            linkEl.textContent = url;
            linkEl.classList.remove('hidden');
        } else {
            linkEl.removeAttribute('href');
            linkEl.textContent = '';
            linkEl.classList.add('hidden');
        }
    }

    const stateEl = el('pub-dest-state');
    if (stateEl) {
        const missingToken = Boolean(cfg.github_repo) && cfg.github_token_set === false;
        stateEl.textContent = missingToken ? 'Falta el token' : 'Listo';
        stateEl.classList.toggle('chip-warn', missingToken);
    }
}

// Base pública a la que apuntarán los enlaces del pack.
function publicBase() {
    const cfg = lastCfg || {};
    let base = (cfg.domain || '').trim().replace(/\/+$/, '');
    if ((!base || LOCAL_URL_RE.test(base)) && cfg.github_repo && cfg.github_repo.includes('/')) {
        const [user, name] = cfg.github_repo.split('/');
        base = `https://${user.toLowerCase()}.github.io/${name}`;
    }
    return base;
}

// Pide el pack.toml al agente para mostrarlo; la respuesta llega por consumePackToml.
function requestPackToml() {
    const id = current.id;
    const pre = el('pv-packtoml');
    if (!id || !pre) return;
    awaitingPackToml = true;
    readFile(id, 'pack.toml', 'packwiz').catch(() => {
        awaitingPackToml = false;
        pre.textContent = 'No pude leer el pack.toml.';
    });
}

// Recibe el contenido de pack.toml pedido por la vista previa. Devuelve true si lo
// consumió, para que el explorador de archivos no lo abra en su editor.
export function consumePackToml(data) {
    const path = String(data.path || '').replace(/^\/+/, '');
    if (!awaitingPackToml || data.scope !== 'packwiz' || path !== 'pack.toml') return false;
    awaitingPackToml = false;
    const pre = el('pv-packtoml');
    if (!pre) return true;
    const text = data.content;
    pre.textContent = text && text.trim()
        ? text
        : 'Todavía no hay pack.toml: se crea al añadir el primer mod o al publicar.';
    const index = (text || '').match(/^\s*file\s*=\s*"([^"]+)"/m);
    const hint = el('pv-packtoml-hint');
    if (hint) {
        const base = publicBase();
        const key = (el('pw-publish-input')?.value || '').trim() || '<carpeta>';
        hint.textContent = index
            ? `Apunta a ${index[1]}, que se publicará en ${/^https?:\/\//i.test(base) ? base : 'https://tu-dominio'}/${key}/${index[1]}`
            : '';
    }
    return true;
}

let measuredPack = null;
export function renderPackQuota(id, quota) {
    measuredPack = { id, quota };
    renderPreview();
}

function showQuota(checks, github) {
    const box = el('pv-quota');
    const quota = measuredPack?.id === current.id && measuredPack.quota;
    box.hidden = !github || !quota;
    if (box.hidden) return;
    const { used, pack_limit, file_limit, oversized } = quota;
    const mib = bytes => (bytes / 1048576).toLocaleString('es', { maximumFractionDigits: 2 });
    el('pv-weight').textContent = `Archivos propios · ${mib(used)} de ${mib(pack_limit)} MiB · máximo ${mib(file_limit)} MiB por archivo`;
    el('pv-usage').max = pack_limit;
    el('pv-usage').value = used;
    if (oversized || used > pack_limit) {
        const reason = oversized ? `${oversized} supera el límite por archivo` : 'El pack supera la cuota de GitHub';
        checks.push(['warn', `${reason}. Podés compartir un .mrpack de hasta 40 MiB por archivo o código.`]);
    }
}

// Vista previa en vivo de lo que verán los jugadores y de lo que se publicará.
function renderPreview() {
    const root = el('publish-preview');
    if (!root) return;
    const cfg = lastCfg || {};
    const key = (el('pw-publish-input')?.value || '').trim();
    const address = (el('pw-publish-server-address')?.value || '').trim();
    const port = Number(el('pw-publish-server-port')?.value) || 25565;
    const featured = Boolean(el('pw-publish-featured')?.checked);
    const title = (el('detail-title')?.textContent || key || 'Tu modpack').trim();
    const loader = LOADERS[current.type] || current.type || '';
    const mc = current.mcVersion || '';
    const base = publicBase();
    const hasBase = /^https?:\/\//i.test(base);

    // Tarjeta tal como la verá el jugador.
    el('pv-title').textContent = title;
    el('pv-featured').classList.toggle('hidden', !featured);
    el('pv-chips').replaceChildren(
        ...[loader, mc && `MC ${mc}`].filter(Boolean).map((t) => h('span', { className: 'chip' }, t)));
    el('pv-server').textContent = address ? `Servidor: ${address}:${port}` : 'Sin servidor asociado';
    const img = el('pv-cover-img');
    img.hidden = !coverUrl;
    if (coverUrl) img.src = coverUrl; else img.removeAttribute('src');
    el('pv-cover-empty').classList.toggle('hidden', Boolean(coverUrl));

    // Comprobaciones antes de publicar.
    const checks = [];
    showQuota(checks, cfg.github_repo);
    checks.push(PACK_KEY_RE.test(key)
        ? ['ok', `Carpeta pública: ${key}`]
        : ['warn', 'Escribe la carpeta pública (letras, números, - y _; sin espacios).']);
    if (cfg.github_repo && cfg.github_token_set === false) checks.push(['warn', 'Falta el token de GitHub en Publicación.']);
    else if (cfg.github_repo) checks.push(['ok', `Se publicará en GitHub Pages (${cfg.github_repo}).`]);
    else if (cfg.ssh_host) checks.push(['ok', `Se subirá por SSH a ${cfg.ssh_host}.`]);
    else checks.push(['ok', 'Se publicará en la carpeta local de este equipo.']);
    if (!hasBase || LOCAL_URL_RE.test(base)) checks.push(['warn', 'La URL pública es local: solo tú podrás descargar el pack.']);
    checks.push([coverUrl ? 'ok' : 'info', coverUrl ? 'Portada nueva lista.' : 'Sin portada nueva: se conserva la anterior.']);
    checks.push([address ? 'ok' : 'info', address ? `El botón Jugar mostrará ${address}:${port}.` : 'Sin dirección: el launcher no mostrará servidor.']);
    el('pv-checks').replaceChildren(...checks.map(([kind, text]) => h('li', { className: kind }, text)));

    // Enlaces y entrada del catálogo.
    const root_ = hasBase ? base : 'https://tu-dominio';
    const packUrl = `${root_}/${key || '<carpeta>'}/pack.toml`;
    const urls = [['Catálogo', `${root_}/modpacks.json`], ['Pack', packUrl]];
    el('pv-urls').replaceChildren(...urls.map(([label, url]) =>
        h('li', {}, h('span', {}, label), h('code', {}, url))));
    const entry = { title, mc_version: mc, loader_name: loader, packwiz_url: packUrl, image: coverUrl ? `${root_}/images/<portada>` : '(se conserva)', featured };
    if (address) entry.server = { address, port };
    el('pv-json').textContent = JSON.stringify({ [key || '<carpeta>']: entry }, null, 2);
}

function initPreview() {
    for (const id of ['pw-publish-input', 'pw-publish-featured', 'pw-publish-server-address', 'pw-publish-server-port']) {
        el(id)?.addEventListener('input', renderPreview);
        el(id)?.addEventListener('change', renderPreview);
    }
    el('tab-btn-publish')?.addEventListener('click', renderPreview);
    el('btn-pv-copy')?.addEventListener('click', async () => {
        try {
            await navigator.clipboard.writeText(el('pv-json').textContent);
            toastSuccess('JSON copiado');
        } catch {
            toastWarning('No pude copiar: selecciona el texto y usa Ctrl+C');
        }
    });
    renderPreview();
}

// Vista previa de la portada elegida, antes de publicar.
function initCoverPreview() {
    const input = el('pw-publish-image');
    const box = el('pw-publish-image-preview');
    if (!input || !box) return;
    const img = box.querySelector('img');
    let url = null;
    input.addEventListener('change', () => {
        if (url) URL.revokeObjectURL(url);
        const file = input.files[0];
        url = file ? URL.createObjectURL(file) : null;
        coverUrl = url;
        renderPreview();
        if (url) img.src = url; else img.removeAttribute('src');
        box.dataset.empty = url ? 'false' : 'true';
    });
}

export function initPublishTab() {
    initCoverPreview();
    el('pv-share')?.addEventListener('click', () => {
        const summary = el('invite-summary');
        summary.closest('details').open = true;
        summary.focus();
        summary.scrollIntoView({block: 'center'});
    });
    initPreview();
    const tabBtn = el('tab-btn-publish');
    if (tabBtn) {
        tabBtn.addEventListener('click', async () => {
            requestPackToml();
            if (current.id) listPackwizMods(current.id).catch(error => toastError(String(error)));
            try {
                await getPublishConfigRemote();
            } catch (e) {
                toastError(e, 'No se pudo leer la configuración de publicación');
            }
        });
    }

    const btnChange = el('btn-pub-change-dest');
    if (btnChange) {
        btnChange.addEventListener('click', () => el('btn-publish-settings')?.click());
    }
}
