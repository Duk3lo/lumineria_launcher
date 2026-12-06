// Funciones puras del explorador de archivos: rutas, migas, búsqueda, orden e iconos.
// Sin DOM ni red. Las rutas usan "/" y la raíz es ".", como en el protocolo del agente.

export const ROOT = '.';
export const MAX_SEARCH_RESULTS = 300;

export const SORT_MODES = [
    { value: 'folders', label: 'Carpetas primero, A-Z' },
    { value: 'az', label: 'Nombre A-Z' },
    { value: 'za', label: 'Nombre Z-A' },
    { value: 'type', label: 'Tipo' },
];

const collator = new Intl.Collator('es', { numeric: true, sensitivity: 'base' });

export function joinPath(folder, name) {
    return folder === ROOT ? name : `${folder}/${name}`;
}

export function parentPath(path) {
    if (path === ROOT || !path.includes('/')) return ROOT;
    return path.slice(0, path.lastIndexOf('/'));
}

export function baseName(path) {
    return path === ROOT ? '' : path.slice(path.lastIndexOf('/') + 1);
}

// true si `path` es `folder` o cuelga de él. La raíz contiene todo.
export function isInside(path, folder) {
    if (folder === ROOT) return true;
    return path === folder || path.startsWith(`${folder}/`);
}

// Tras mover `from` a `to`, devuelve la nueva ruta de `path` (o `path` si no cambia).
export function remapPath(path, from, to) {
    if (!path) return path;
    if (path === from) return to;
    if (path.startsWith(`${from}/`)) return to + path.slice(from.length);
    return path;
}

export function findNode(nodes, path) {
    for (const node of nodes) {
        if (node.path === path) return node;
        if (node.children && isInside(path, node.path)) {
            const found = findNode(node.children, path);
            if (found) return found;
        }
    }
    return null;
}

export function childrenOf(tree, folder) {
    if (folder === ROOT) return tree;
    return findNode(tree, folder)?.children ?? [];
}

// Migas de pan de una ruta: [{ name, path }], empezando por la raíz.
export function breadcrumbs(folder) {
    const crumbs = [{ name: 'Raíz', path: ROOT }];
    if (folder === ROOT) return crumbs;
    const parts = folder.split('/');
    parts.forEach((name, i) => crumbs.push({ name, path: parts.slice(0, i + 1).join('/') }));
    return crumbs;
}

// Nombre válido para un elemento: sin barras y no "." ni "..".
export function validName(name) {
    return name.length > 0 && !/[\\/]/.test(name) && name !== '.' && name !== '..';
}

// `icon` es el id del sprite Lucide (ver core/icons.js), no un emoji.
const FOLDER_KIND = { icon: 'folder', label: 'Carpeta' };
const FILE_KIND = { icon: 'file', label: 'Archivo' };
const KINDS_BY_EXT = [
    { exts: ['jar'], icon: 'puzzle', label: 'Mod o plugin (.jar)' },
    { exts: ['zip', 'tar', 'gz', '7z'], icon: 'archive', label: 'Comprimido' },
    { exts: ['toml', 'json', 'yml', 'yaml', 'conf', 'cfg', 'ini', 'properties'], icon: 'settings', label: 'Configuración' },
    { exts: ['txt', 'md', 'log'], icon: 'file', label: 'Texto' },
    { exts: ['png', 'jpg', 'jpeg', 'webp', 'gif'], icon: 'file', label: 'Imagen' },
];

// Icono (id Lucide) y etiqueta según el tipo, a partir de la extensión.
export function fileKind(node) {
    if (node.is_dir) return FOLDER_KIND;
    const dot = node.name.lastIndexOf('.');
    const ext = dot > 0 ? node.name.slice(dot + 1).toLowerCase() : '';
    return KINDS_BY_EXT.find(k => k.exts.includes(ext)) ?? FILE_KIND;
}

const byName = (a, b) => collator.compare(a.name, b.name);
const SORTERS = {
    folders: (a, b) => (a.is_dir === b.is_dir ? byName(a, b) : a.is_dir ? -1 : 1),
    az: byName,
    za: (a, b) => byName(b, a),
    type: (a, b) => collator.compare(fileKind(a).label, fileKind(b).label) || byName(a, b),
};

export function sortNodes(nodes, mode = 'folders') {
    return [...nodes].sort(SORTERS[mode] ?? SORTERS.folders);
}

// Busca por nombre en todo el árbol. Devuelve como mucho MAX_SEARCH_RESULTS nodos.
export function searchNodes(tree, query) {
    const q = query.trim().toLocaleLowerCase('es');
    const found = [];
    if (!q) return found;
    const walk = (nodes) => {
        for (const node of nodes) {
            if (found.length >= MAX_SEARCH_RESULTS) return;
            if (node.name.toLocaleLowerCase('es').includes(q)) found.push(node);
            if (node.children) walk(node.children);
        }
    };
    walk(tree);
    return found;
}
