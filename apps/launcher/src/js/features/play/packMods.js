// Sección plegable «Incluye N mods» de la tarjeta de "Jugar ahora".
// Se carga en segundo plano: si falla o el pack no tiene mods, no muestra nada.
import { invoke, openExternal } from '../../core/tauri.js';
import { icon } from '../../core/icons.js';
import { createEl } from '../../core/domSafety.js';

// Hosts permitidos para abrir la web de un mod desde la lista.
const WEB_HOSTS = new Set(['modrinth.com', 'www.curseforge.com', 'github.com']);

// Lista de mods por URL del pack. Se guarda en disco (localStorage): al volver a abrir el launcher
// se ve al instante y solo se consulta el servidor si pasaron más de REFRESH_MS o se pulsa «Actualizar».
const REFRESH_MS = 2 * 60 * 1000;
const STORE_PREFIX = 'lumineria.packMods:';
const cache = new Map();

function readStored(url) {
    try {
        const raw = JSON.parse(localStorage.getItem(STORE_PREFIX + url) || 'null');
        return raw && Array.isArray(raw.mods) ? raw : null;
    } catch {
        return null;
    }
}

function writeStored(url, mods) {
    try {
        localStorage.setItem(STORE_PREFIX + url, JSON.stringify({ at: Date.now(), mods }));
    } catch (e) {
        console.warn('No se pudo guardar la lista de mods:', e);
    }
}

function safeHttpsUrl(raw) {
    if (typeof raw !== 'string' || !raw) return null;
    try {
        const parsed = new URL(raw);
        if (parsed.protocol !== 'https:' || parsed.username || parsed.password) return null;
        return parsed.href;
    } catch {
        return null;
    }
}

function safeWebsite(raw) {
    const href = safeHttpsUrl(raw);
    if (!href) return null;
    return WEB_HOSTS.has(new URL(href).hostname) ? href : null;
}

const KIND_ICON = { config: 'settings', defaults: 'user', resourcepack: 'palette', shader: 'eye', other: 'package' };

function puzzleIcon(mod) {
    return icon(KIND_ICON[mod?.kind] || 'puzzle', { size: 18 });
}

export function modIcon(mod) {
    const wrap = createEl('span', { className: 'play-mod-icon' });
    const src = safeHttpsUrl(mod.icon_url);
    if (!src) {
        wrap.append(puzzleIcon(mod));
        return wrap;
    }
    const img = createEl('img', {
        attrs: { alt: '', loading: 'lazy', decoding: 'async', draggable: 'false', width: 28, height: 28 },
    });
    img.addEventListener('error', () => wrap.replaceChildren(puzzleIcon(mod)), { once: true });
    img.src = src;
    wrap.append(img);
    return wrap;
}

// Jars propios (sin ficha en Modrinth) llegan como «lumineriabase-fabric-mc1.21.1-1.0.0»: se deja solo el nombre.
export function prettyName(raw) {
    if (typeof raw !== 'string') return '';
    const cut = raw.search(/[-_](fabric|neoforge|forge|quilt|mc\d)|[-_.]v?\d/i);
    const base = (cut > 0 ? raw.slice(0, cut) : raw).replace(/[-_]+/g, ' ').trim();
    return base ? base.charAt(0).toUpperCase() + base.slice(1) : raw;
}

function modRow(mod) {
    const name = prettyName(mod.name);
    const row = createEl('li', { className: 'play-mod' });
    row.append(
        modIcon(mod),
        createEl('span', { className: 'play-mod-name', text: name, attrs: { title: name } }),
    );
    if (mod.side === 'client') {
        row.append(createEl('span', { className: 'play-mod-tag', text: 'Cliente' }));
    }
    const site = safeWebsite(mod.website);
    if (site) {
        const btn = createEl('button', {
            className: 'play-mod-link',
            attrs: { type: 'button', title: 'Abrir web del mod', 'aria-label': `Abrir web de ${name || 'el mod'}` },
        });
        btn.append(icon('external-link', { size: 16 }));
        btn.addEventListener('click', () => {
            openExternal(site).catch((e) => console.warn('No se pudo abrir el enlace del mod:', e));
        });
        row.append(btn);
    }
    return row;
}

const SECTIONS = [
    { kind: 'mod', label: 'Mods', icon: 'puzzle' },
    { kind: 'config', label: 'Configuración', icon: 'settings' },
    { kind: 'defaults', label: 'Valores iniciales', icon: 'user' },
    { kind: 'resourcepack', label: 'Resource packs', icon: 'palette' },
    { kind: 'shader', label: 'Shaders', icon: 'eye' },
    { kind: 'other', label: 'Otros', icon: 'package' },
];
const kindOf = (m) => m.kind || 'mod'; // copias guardadas antiguas no traen tipo
const SIDE_TEXT = { both: 'Cliente y servidor', client: 'Solo cliente', server: 'Solo servidor' };
const TEXT_KINDS = new Set(['config', 'defaults', 'other']);

const COUNT_TEXT = {
    mod: ['mod', 'mods'],
    config: ['archivo de configuración', 'archivos de configuración'],
    defaults: ['archivo de valores iniciales', 'archivos de valores iniciales'],
    resourcepack: ['resource pack', 'resource packs'],
    shader: ['shader', 'shaders'],
    other: ['archivo extra', 'archivos extra'],
};

/** «Incluye 7 mods, 1 archivo de configuración y 1 resource pack». */
function summaryText(mods) {
    const parts = SECTIONS
        .map((s) => [s.kind, mods.filter((m) => kindOf(m) === s.kind).length])
        .filter(([, n]) => n > 0)
        .map(([kind, n]) => `${n} ${COUNT_TEXT[kind][n === 1 ? 0 : 1]}`);
    if (parts.length <= 1) return `Incluye ${parts[0] || '0 mods'}`;
    return `Incluye ${parts.slice(0, -1).join(', ')} y ${parts[parts.length - 1]}`;
}

/** Vista previa de un elemento: ficha del mod o el contenido de texto de un archivo de configuración. */
function fillPreview(box, mod, packUrl) {
    box.replaceChildren();
    const head = createEl('div', { className: 'play-preview-head' }, [
        modIcon(mod),
        createEl('div', { className: 'play-preview-title' }, [
            createEl('strong', { text: prettyName(mod.name) || mod.name }),
            createEl('small', { text: `${SIDE_TEXT[mod.side] || 'Cliente y servidor'}${mod.filename ? ` · ${mod.filename}` : ''}` }),
        ]),
    ]);
    const site = safeWebsite(mod.website);
    if (site) {
        const open = createEl('button', { className: 'secondary-btn play-preview-open', text: 'Abrir web', attrs: { type: 'button' } });
        open.addEventListener('click', () => openExternal(site).catch((e) => console.warn(e)));
        head.append(open);
    }
    box.append(head);
    if (!TEXT_KINDS.has(kindOf(mod)) || !mod.filename) return;
    const pre = createEl('pre', { className: 'play-preview-text', text: 'Cargando…' });
    box.append(pre);
    invoke('fetch_pack_file_text', { packUrl, path: mod.filename }).then(
        (text) => { if (pre.isConnected) pre.textContent = text ?? 'No se pudo mostrar el contenido.'; },
        () => { if (pre.isConnected) pre.textContent = 'No se pudo mostrar el contenido.'; },
    );
}

/** Pestañas por tipo de contenido, lista del tipo elegido y vista previa del elemento pulsado. */
function buildSections(mods, packUrl, wanted) {
    const groups = SECTIONS.map((s) => ({ ...s, items: mods.filter((m) => kindOf(m) === s.kind) })).filter((g) => g.items.length > 0);
    let active = groups.find((g) => g.kind === wanted) || groups[0];
    const tabs = createEl('div', { className: 'play-tabs', attrs: { role: 'tablist' } });
    const list = createEl('ul', { className: 'play-mods-list' });
    const preview = createEl('div', { className: 'play-preview hidden' });
    const root = createEl('div', { className: 'play-sections' }, [tabs, list, preview]);

    const showList = () => {
        tabs.replaceChildren(...groups.map((g) => {
            const tab = createEl('button', {
                className: `play-tab${g === active ? ' active' : ''}`,
                attrs: { type: 'button', role: 'tab', 'aria-selected': String(g === active) },
            }, [icon(g.icon, { size: 14 }), createEl('span', { text: `${g.label} ${g.items.length}` })]);
            tab.addEventListener('click', () => {
                active = g;
                root.closest('details')?.setAttribute('data-section', g.kind);
                preview.classList.add('hidden');
                showList();
            });
            return tab;
        }));
        list.replaceChildren(...active.items.map((m) => {
            const row = modRow(m);
            row.classList.add('selectable');
            row.addEventListener('click', (ev) => {
                if (ev.target.closest('.play-mod-link')) return; // el botón de la web no abre la vista previa
                list.querySelectorAll('.play-mod.selected').forEach((r) => r.classList.remove('selected'));
                row.classList.add('selected');
                preview.classList.remove('hidden');
                fillPreview(preview, m, packUrl);
            });
            return row;
        }));
    };
    showList();
    return root;
}

function fetchMods(url) {
    if (!cache.has(url)) {
        const promise = invoke('fetch_pack_mods', { packUrl: url }).then(
            (list) => {
                const mods = Array.isArray(list) ? list : [];
                writeStored(url, mods);
                return mods;
            },
            () => null, // fallo de red: se conserva lo que había
        ).finally(() => { if (cache.get(url) === promise) cache.delete(url); });
        cache.set(url, promise);
    }
    return cache.get(url);
}

/** Mods del pack con su icono y nombre. Usa la copia guardada si es reciente; si no, pregunta al servidor. */
export async function getPackMods(url) {
    if (!url) return [];
    const stored = readStored(url);
    if (stored && Date.now() - stored.at < REFRESH_MS) return stored.mods;
    const fresh = await fetchMods(url);
    return fresh || stored?.mods || [];
}

/** Olvida las listas guardadas para que la próxima vez se pidan de nuevo al servidor. */
export function clearPackModsCache(details) {
    cache.clear();
    try {
        Object.keys(localStorage).filter((k) => k.startsWith(STORE_PREFIX)).forEach((k) => localStorage.removeItem(k));
    } catch (e) {
        console.warn(e);
    }
    if (details) delete details.dataset.packUrl;
}

/**
 * Prepara la sección de mods de `details` para `packUrl`. No espera a la red:
 * la sección aparece solo cuando hay mods y se ignora si cambia el pack mientras carga.
 */
export function showPackMods(details, packUrl) {
    const url = packUrl || '';
    const sameUrl = details.dataset.packUrl === url;
    if (sameUrl && Date.now() - Number(details.dataset.checkedAt || 0) < REFRESH_MS) return;
    if (!sameUrl) {
        details.dataset.packUrl = url;
        details.classList.add('hidden');
        details.replaceChildren();
    }
    details.dataset.checkedAt = String(Date.now());
    if (!url) return;

    // Abierta por defecto; si el jugador la cierra, se respeta.
    if (!details.dataset.bound) {
        details.dataset.bound = '1';
        details.addEventListener('toggle', () => { details.dataset.closed = details.open ? '' : '1'; });
    }
    const draw = (mods) => {
        if (details.dataset.packUrl !== url || mods.length === 0) return;
        details.replaceChildren(
            createEl('summary', { className: 'play-mods-summary', text: summaryText(mods) }),
            buildSections(mods, url, details.dataset.section),
        );
        details.classList.remove('hidden');
        details.open = details.dataset.closed !== '1';
    };
    const stored = readStored(url);
    if (stored) draw(stored.mods);
    if (stored && Date.now() - stored.at < REFRESH_MS) return;
    fetchMods(url).then((mods) => {
        if (mods && (!stored || JSON.stringify(mods) !== JSON.stringify(stored.mods))) draw(mods);
    });
}
