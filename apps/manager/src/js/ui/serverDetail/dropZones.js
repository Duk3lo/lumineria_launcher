// Zonas de soltado: mientras se arrastra un archivo sobre la pestaña de mods aparece una
// rejilla con cada destino (mods, configuración, valores iniciales…). Se suelta sobre el que
// toque y el archivo va directo a su carpeta del pack.
import { listen } from '../../core/tauri.js';
import { h } from '../../utils/dom.js';
import { icon } from '../../core/icons.js';

export const ZONES = [
    { folder: 'mods', icon: 'puzzle', label: 'Mods', hint: '.jar' },
    { folder: 'config', icon: 'settings', label: 'Configuración', hint: '.json · .toml · .cfg' },
    { folder: 'lumineria-defaults', icon: 'user', label: 'Archivos iniciales', hint: 'Raíz de Minecraft' },
    { folder: 'resourcepacks', icon: 'palette', label: 'Resource packs', hint: '.zip' },
    { folder: 'shaderpacks', icon: 'eye', label: 'Shaders', hint: '.zip' },
];

const CONFIG_EXT = new Set(['json', 'json5', 'txt', 'toml', 'properties', 'yml', 'yaml', 'cfg', 'conf', 'ini', 'snbt']);

let overlay = null;
let dropFolder = null; // zona sobre la que se soltó (se consume una vez)
let hoverZone = null; // última zona bajo el cursor durante el arrastre (respaldo para drop-at)

/** Carpeta del pack para un archivo cuando no se soltó sobre ninguna zona concreta. */
export function autoFolder(fileName, fallback) {
    const name = fileName.toLowerCase();
    const ext = name.includes('.') ? name.split('.').pop() : '';
    if (name === 'options.txt') return 'lumineria-defaults';
    if (ext === 'jar') return fallback;
    if (ext === 'zip') return fallback.startsWith('lumineria-defaults/') ? fallback : 'resourcepacks';
    if (CONFIG_EXT.has(ext)) return fallback === 'mods' ? 'config' : fallback;
    return fallback;
}

/** Extensiones que se aceptan al arrastrar (las mismas que valida Rust). */
export function isDroppable(path) {
    const ext = path.toLowerCase().split('.').pop();
    return ext === 'jar' || ext === 'zip' || CONFIG_EXT.has(ext);
}

export function takeDropFolder() {
    const folder = dropFolder;
    dropFolder = null;
    return folder;
}

function build() {
    const zones = ZONES.map((z) => h('div', { className: 'drop-zone', dataset: { dropZone: z.folder } },
        icon(z.icon, { size: 34 }),
        h('strong', {}, z.label),
        h('small', {}, z.hint),
    ));
    return h('div', { id: 'pw-drop-overlay', className: 'drop-overlay hidden', 'aria-hidden': 'true' },
        h('p', { className: 'drop-title' }, 'Suelta el archivo en su sección'),
        h('div', { className: 'drop-grid' }, ...zones),
    );
}

// El overlay tiene pointer-events: none, así que elementFromPoint no lo ve: se compara
// la posición del cursor con el rectángulo de cada zona (solo si el overlay está visible).
function zoneAt(physX, physY) {
    if (!overlay || overlay.classList.contains('hidden')) return null;
    const ratio = window.devicePixelRatio || 1;
    const x = physX / ratio;
    const y = physY / ratio;
    for (const zone of overlay.querySelectorAll('[data-drop-zone]')) {
        const r = zone.getBoundingClientRect();
        if (x >= r.left && x <= r.right && y >= r.top && y <= r.bottom) return zone;
    }
    return null;
}

function onModsTab() {
    const pane = document.getElementById('tab-packwiz');
    const detail = document.getElementById('view-server-detail');
    return !!pane && !pane.classList.contains('hidden') && !!detail && !detail.classList.contains('hidden');
}

export function initDropZones() {
    overlay = build();
    document.body.append(overlay);

    listen('drop-hover', (event) => {
        const [active, x, y] = event.payload;
        const show = active && onModsTab();
        overlay.classList.toggle('hidden', !show);
        if (!show) return;
        const hit = zoneAt(x, y);
        hoverZone = hit;
        overlay.querySelectorAll('.drop-zone').forEach((z) => z.classList.toggle('active', z === hit));
    }).catch(() => {});

    // Llega justo antes del evento con las rutas: se recuerda sobre qué zona cayó.
    // Si el overlay ya se ocultó, vale la última zona en la que estuvo el cursor.
    listen('drop-at', (event) => {
        const [x, y] = event.payload;
        dropFolder = (zoneAt(x, y) || hoverZone)?.dataset.dropZone || null;
        hoverZone = null;
    }).catch(() => {});
}
