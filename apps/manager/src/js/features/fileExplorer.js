import { showConfirm, showPrompt } from '../ui/confirmModal.js';
import { toastWarning, toastError, toastSuccess } from '../ui/toast.js';
import { withGuard } from '../ui/guard.js';
import {
    readFile as apiReadFile,
    writeFile as apiWriteFile,
    deleteFile as apiDeleteFile,
    createDirectory as apiCreateDirectory,
    uploadMod as apiUploadFile,
    listPackwizFiles as apiListFiles,
    moveFile as apiMoveFile,
} from './actions.js';
import { h, setOptions } from '../utils/dom.js';
import { icon, iconText } from '../core/icons.js';
import {
    ROOT, joinPath, parentPath, baseName, isInside, remapPath, findNode, childrenOf,
    breadcrumbs, fileKind, sortNodes, searchNodes, validName, SORT_MODES, MAX_SEARCH_RESULTS,
} from '../utils/fileTree.js';

const RELOAD_DELAY_MS = 500;

// ids: { tree, selectedPath, folderPanel, filePanel, uploadInput, btnUpload,
//        btnCreateDir, btnDeleteDir, fileEditor, btnSaveFile, btnDeleteFile, btnRefreshTree,
//        dropZone }
// `tree` es el contenedor del explorador: se construye aquí (migas, subir nivel,
// buscador, orden, lista y estado vacío). Se navega por carpetas; cada acción tiene
// teclado, botón visible en la fila y entrada en el menú contextual. `dropZone` recibe
// archivos arrastrados desde el sistema y los sube a la carpeta actual.
export function createFileExplorer({ scope, ids }) {
    const el = (id) => document.getElementById(id);

    let currentServerId = null;
    let folder = ROOT;     // carpeta que se muestra
    let openFile = null;   // archivo abierto en el editor
    let selected = null;   // última fila usada
    let tree = null;       // null hasta la primera respuesta del agente
    let filter = '';
    let sortMode = 'folders';
    let dirty = false;     // el editor tiene cambios sin guardar
    let menuPath = null;   // ruta del menú contextual abierto
    let ui = null;         // elementos del explorador, creados en init()

    // ---------- Construcción del explorador ----------

    function buildBrowser() {
        const container = el(ids.tree);
        if (!container) return null;
        container.classList.add('fx-tree');

        const crumbs = h('nav', { className: 'fx-crumbs', 'aria-label': 'Ruta actual' });
        const up = h('button', { type: 'button', className: 'secondary-btn fx-up', title: 'Subir a la carpeta padre (Retroceso)' }, iconText('arrow-left', 'Subir nivel'));
        const search = h('input', {
            type: 'search', className: 'fx-search', placeholder: 'Buscar por nombre...',
            'aria-label': 'Buscar archivos por nombre', autocomplete: 'off',
        });
        const sort = h('select', { className: 'fx-sort', 'aria-label': 'Ordenar archivos' });
        setOptions(sort, SORT_MODES);
        sort.value = sortMode;
        const toolbar = h('div', { className: 'fx-toolbar' }, up, search, sort);
        const status = h('p', { className: 'fx-status', role: 'status' });
        const emptyText = h('p', { className: 'fx-empty-text' });
        const emptyUpload = h('button', { type: 'button', className: 'primary-btn btn-sm' },
            iconText('upload', 'Subir archivos'));
        const empty = h('div', { className: 'fx-empty hidden' },
            icon('folder-open', { size: 32 }), emptyText, emptyUpload);
        const list = h('ul', { className: 'fx-list', 'aria-label': scope === 'packwiz' ? 'Archivos del modpack' : 'Archivos del servidor' });
        const menu = h('div', { className: 'fx-menu hidden', role: 'menu', 'aria-label': 'Acciones del elemento' });
        container.replaceChildren(crumbs, toolbar, status, empty, list, menu);

        return { container, crumbs, up, search, sort, status, empty, emptyText, emptyUpload, list, menu };
    }

    // Archivos arrastrados desde el sistema (no filas internas del explorador).
    function isFileDrag(e) {
        return Array.from(e.dataTransfer?.types ?? []).includes('Files');
    }

    function rowFor(node, showPath) {
        const kind = fileKind(node);
        const main = h('button', {
            type: 'button', className: 'fx-row-main', title: node.path,
            draggable: 'true',
            dataset: {
                act: 'open', path: node.path, isdir: String(node.is_dir),
                ...(node.is_dir ? { dropFolder: node.path } : {}),
            },
        },
            h('span', { className: 'fx-icon', 'aria-hidden': 'true' }, icon(kind.icon)),
            h('span', { className: 'fx-name' }, node.name),
            showPath ? h('span', { className: 'fx-path' }, parentPath(node.path)) : null,
            h('span', { className: 'fx-kind' }, kind.label),
        );
        const actions = h('span', { className: 'fx-actions' },
            h('button', {
                type: 'button', className: 'fx-action', title: 'Renombrar (F2)',
                'aria-label': `Renombrar ${node.name}`, dataset: { act: 'rename', path: node.path },
            }, 'Renombrar'),
            h('button', {
                type: 'button', className: 'fx-action fx-danger', title: 'Mover a la papelera (Supr)',
                'aria-label': `Mover ${node.name} a la papelera`, dataset: { act: 'delete', path: node.path },
            }, icon('trash')),
        );
        return h('li', { className: 'fx-row' }, main, actions);
    }

    function mainRows() {
        return [...ui.list.querySelectorAll('.fx-row-main')];
    }

    // ---------- Render ----------

    function renderCrumbs() {
        const hadFocus = ui.crumbs.contains(document.activeElement);
        const items = breadcrumbs(folder);
        const buttons = items.map((c, i) => {
            const last = i === items.length - 1;
            const btn = h('button', {
                type: 'button', className: 'fx-crumb',
                'aria-current': last ? 'location' : null,
                dataset: { dropFolder: c.path },
            }, c.name);
            btn.onclick = () => navigate(c.path);
            return h('li', {}, btn);
        });
        ui.crumbs.replaceChildren(h('ol', { className: 'fx-crumb-list' }, ...buttons));
        if (hadFocus) {
            const all = ui.crumbs.querySelectorAll('.fx-crumb');
            all[all.length - 1]?.focus();
        }
        ui.up.disabled = folder === ROOT;
        ui.up.dataset.dropFolder = parentPath(folder);
    }

    function markSelected() {
        for (const row of mainRows()) {
            const on = row.dataset.path === selected;
            row.classList.toggle('is-selected', on);
            if (on) row.setAttribute('aria-current', 'true');
            else row.removeAttribute('aria-current');
        }
    }

    function renderList() {
        const query = filter.trim();
        if (tree === null) {
            ui.list.replaceChildren();
            ui.status.textContent = 'Cargando árbol de archivos...';
            return;
        }

        let nodes;
        let emptyMessage;
        if (query) {
            nodes = searchNodes(tree, query);
            emptyMessage = `Ningún elemento coincide con «${query}».`;
        } else {
            nodes = sortNodes(childrenOf(tree, folder), sortMode);
            emptyMessage = folder === ROOT ? 'Todavía no hay archivos aquí.' : 'Esta carpeta está vacía.';
        }

        const hadFocus = ui.list.contains(document.activeElement);
        ui.list.replaceChildren(...nodes.map(node => rowFor(node, Boolean(query))));

        const rows = mainRows();
        const focusTarget = rows.find(r => r.dataset.path === selected) ?? rows[0];
        rows.forEach(r => { r.tabIndex = r === focusTarget ? 0 : -1; });
        markSelected();
        if (hadFocus && focusTarget) focusTarget.focus();

        // Estado vacío con mensaje claro; con búsqueda no ofrece subir (no hay carpeta destino clara).
        ui.empty.classList.toggle('hidden', rows.length > 0);
        if (rows.length === 0) {
            ui.status.textContent = '';
            ui.emptyText.textContent = query
                ? emptyMessage
                : folder === ROOT
                    ? 'Aquí todavía no hay nada. Sube archivos o crea una carpeta para empezar.'
                    : 'Esta carpeta está vacía. Arrastra archivos aquí o usa el botón para subirlos.';
            ui.emptyUpload.classList.toggle('hidden', Boolean(query));
        } else if (query && nodes.length >= MAX_SEARCH_RESULTS) {
            ui.status.textContent = `Mostrando los primeros ${MAX_SEARCH_RESULTS} resultados. Afina la búsqueda.`;
        } else {
            ui.status.textContent = `${rows.length} elemento(s)`;
        }
    }

    function updateLocation() {
        const pathEl = el(ids.selectedPath);
        if (!pathEl) return;
        if (openFile) pathEl.textContent = `/${openFile}`;
        else pathEl.textContent = folder === ROOT ? '/ (Raíz)' : `/${folder}`;
    }

    function showPanels() {
        const folderPanel = el(ids.folderPanel);
        const filePanel = el(ids.filePanel);
        folderPanel?.classList.toggle('hidden', openFile !== null);
        filePanel?.classList.toggle('hidden', openFile === null);
        el(ids.btnDeleteDir)?.classList.toggle('hidden', folder === ROOT);
    }

    function renderAll() {
        if (!ui) return;
        renderCrumbs();
        renderList();
        updateLocation();
        showPanels();
    }

    // ---------- Navegación y editor ----------

    // Pregunta antes de salir del editor con cambios sin guardar.
    async function confirmLeaveEditor() {
        if (openFile === null || !dirty) return true;
        return showConfirm(
            'Tienes cambios sin guardar en este archivo. Si sales ahora se perderán.',
            'Cambios sin guardar',
            { danger: true, confirmLabel: 'Descartar cambios' },
        );
    }

    function closeEditor() {
        openFile = null;
        dirty = false;
    }

    async function navigate(target) {
        if (target === folder && openFile === null && !filter) return;
        if (!(await confirmLeaveEditor())) return;
        folder = target;
        selected = null;
        closeEditor();
        if (ui.search.value) {
            ui.search.value = '';
            filter = '';
        }
        renderAll();
    }

    async function openFileEditor(path) {
        // Ya abierto: no se recarga, para no perder los cambios sin guardar.
        if (openFile === path) return;
        if (!(await confirmLeaveEditor())) return;
        openFile = path;
        dirty = false;
        selected = path;
        const editor = el(ids.fileEditor);
        const save = el(ids.btnSaveFile);
        if (editor) { editor.value = 'Cargando archivo...'; editor.disabled = true; }
        if (save) save.disabled = true;
        renderAll();
        try {
            await apiReadFile(currentServerId, path, scope);
        } catch (e) {
            toastError(e, 'No se pudo abrir el archivo');
            closeEditor();
            renderAll();
        }
    }

    function openNode(path) {
        const node = findNode(tree ?? [], path);
        if (!node) return;
        if (node.is_dir) navigate(path);
        else openFileEditor(path);
    }

    // ---------- Acciones sobre elementos ----------

    function siblingExists(folderPath, name) {
        return childrenOf(tree ?? [], folderPath).some(n => n.name === name);
    }

    // Recarga el árbol tras una operación; el agente responde de forma asíncrona.
    function scheduleReload() {
        setTimeout(() => listFiles(), RELOAD_DELAY_MS);
    }

    // Aplica a la vista el cambio de ruta de un movimiento o renombrado.
    function applyMove(from, to) {
        folder = remapPath(folder, from, to);
        openFile = remapPath(openFile, from, to);
        selected = remapPath(selected, from, to);
    }

    async function rename(path) {
        const current = baseName(path);
        const next = await showPrompt(`Nuevo nombre para '${current}'. No puede contener barras.`, 'Renombrar', current);
        if (!next || next === current) return;
        if (!validName(next)) return void toastWarning('El nombre no puede contener barras ni ser "." o "..".');
        const parent = parentPath(path);
        if (siblingExists(parent, next)) return void toastWarning(`Ya existe "${next}" en esa carpeta.`);
        const dest = joinPath(parent, next);
        try {
            await apiMoveFile(currentServerId, path, dest, scope);
            applyMove(path, dest);
            renderAll();
            scheduleReload();
        } catch (e) {
            toastError(e, 'No se pudo renombrar');
        }
    }

    async function trash(path) {
        const node = findNode(tree ?? [], path);
        if (!node) return;
        const ok = await showConfirm(
            node.is_dir ? `¿Mover TODA la carpeta '${path}' a la papelera?` : `¿Mover '${path}' a la papelera?`,
            node.is_dir ? 'Mover carpeta a la papelera' : 'Mover archivo a la papelera',
            { danger: true, confirmLabel: 'Mover a la papelera' },
        );
        if (!ok) return;
        try {
            await apiDeleteFile(currentServerId, path, scope);
            if (openFile !== null && isInside(openFile, path)) closeEditor();
            if (isInside(folder, path)) folder = parentPath(path);
            selected = null;
            renderAll();
            scheduleReload();
        } catch (e) {
            toastError(e, 'No se pudo mover a la papelera');
        }
    }

    // Mueve `source` dentro de la carpeta `dest` (arrastrar y soltar).
    async function moveInto(source, dest) {
        if (!source || dest === undefined) return;
        if (parentPath(source) === dest || dest === source) return;
        if (dest !== ROOT && isInside(dest, source)) {
            return void toastWarning('No puedes mover una carpeta dentro de sí misma.');
        }
        const name = baseName(source);
        if (siblingExists(dest, name)) return void toastWarning(`Ya existe "${name}" en la carpeta destino.`);
        const target = joinPath(dest, name);
        try {
            await apiMoveFile(currentServerId, source, target, scope);
            applyMove(source, target);
            renderAll();
            scheduleReload();
        } catch (e) {
            toastError(e, 'No se pudo mover el elemento');
        }
    }

    // ---------- Menú contextual ----------

    function closeMenu() {
        if (menuPath === null) return;
        menuPath = null;
        ui.menu.classList.add('hidden');
        ui.menu.replaceChildren();
    }

    function openMenu(path, x, y) {
        const node = findNode(tree ?? [], path);
        if (!node) return;
        closeMenu();
        menuPath = path;
        selected = path;
        markSelected();
        const items = [
            node.is_dir
                ? { icon: 'folder-open', label: 'Entrar en la carpeta', run: () => navigate(path) }
                : { icon: 'file', label: 'Abrir en el editor', run: () => openFileEditor(path) },
            { label: 'Renombrar (F2)', run: () => rename(path) },
            { icon: 'trash', label: 'Mover a la papelera (Supr)', run: () => trash(path) },
        ];
        ui.menu.replaceChildren(...items.map(item => {
            const btn = h('button', { type: 'button', role: 'menuitem' },
                item.icon ? iconText(item.icon, item.label) : item.label);
            btn.onclick = () => { closeMenu(); item.run(); };
            return btn;
        }));
        ui.menu.classList.remove('hidden');
        // Dentro de la ventana: el menú se recoloca si el clic está cerca del borde.
        const width = 240;
        const height = items.length * 44 + 12;
        ui.menu.style.left = `${Math.max(8, Math.min(x, window.innerWidth - width - 8))}px`;
        ui.menu.style.top = `${Math.max(8, Math.min(y, window.innerHeight - height - 8))}px`;
        ui.menu.querySelector('button')?.focus();
    }

    function focusRow(index) {
        const rows = mainRows();
        if (rows.length === 0) return;
        const i = Math.max(0, Math.min(index, rows.length - 1));
        rows[i].focus();
    }

    // ---------- Eventos ----------

    function wireBrowser() {
        const { container, up, search, sort, list, menu, emptyUpload } = ui;

        up.onclick = () => navigate(parentPath(folder));
        emptyUpload.onclick = () => el(ids.uploadInput)?.click();

        search.addEventListener('input', () => {
            filter = search.value;
            renderList();
        });
        search.addEventListener('keydown', (e) => {
            if (e.key === 'Escape' && search.value) {
                e.preventDefault();
                search.value = '';
                filter = '';
                renderList();
            } else if (e.key === 'ArrowDown' || e.key === 'Enter') {
                e.preventDefault();
                focusRow(0);
            }
        });

        sort.addEventListener('change', () => {
            sortMode = sort.value;
            renderList();
        });

        // Clic en una acción de la fila (abrir, renombrar, papelera).
        list.addEventListener('click', (e) => {
            const btn = e.target.closest('button[data-act]');
            if (!btn) return;
            const path = btn.dataset.path;
            if (btn.dataset.act === 'open') openNode(path);
            else if (btn.dataset.act === 'rename') rename(path);
            else if (btn.dataset.act === 'delete') trash(path);
        });

        list.addEventListener('contextmenu', (e) => {
            const row = e.target.closest('.fx-row-main');
            if (!row) return;
            e.preventDefault();
            openMenu(row.dataset.path, e.clientX, e.clientY);
        });

        // Mantiene el foco en la fila enfocada (tabindex en "roving").
        list.addEventListener('focusin', (e) => {
            const row = e.target.closest('.fx-row-main');
            if (!row) return;
            selected = row.dataset.path;
            markSelected();
            mainRows().forEach(r => { r.tabIndex = r === row ? 0 : -1; });
        });

        // Teclado: flechas, Inicio/Fin, Retroceso, F2, Supr y menú contextual.
        container.addEventListener('keydown', (e) => {
            if (e.target.closest('.fx-menu')) return;
            if (e.target.matches('input, select, textarea')) return;
            const row = e.target.closest('.fx-row-main');
            const rows = mainRows();
            const idx = rows.indexOf(row);
            switch (e.key) {
                case 'ArrowDown':
                    if (row) { e.preventDefault(); focusRow(idx + 1); }
                    break;
                case 'ArrowUp':
                    if (row) {
                        e.preventDefault();
                        if (idx <= 0) search.focus(); else focusRow(idx - 1);
                    }
                    break;
                case 'Home':
                    if (row) { e.preventDefault(); focusRow(0); }
                    break;
                case 'End':
                    if (row) { e.preventDefault(); focusRow(rows.length - 1); }
                    break;
                case 'Backspace':
                    e.preventDefault();
                    if (folder !== ROOT) navigate(parentPath(folder));
                    break;
                case 'F2':
                    if (row) { e.preventDefault(); rename(row.dataset.path); }
                    break;
                case 'Delete':
                    if (row) { e.preventDefault(); trash(row.dataset.path); }
                    break;
                case 'ContextMenu':
                case 'F10':
                    if (row && (e.key === 'ContextMenu' || e.shiftKey)) {
                        e.preventDefault();
                        const box = row.getBoundingClientRect();
                        openMenu(row.dataset.path, box.left + 24, box.bottom);
                    }
                    break;
                default:
                    break;
            }
        });

        // Menú: flechas para moverse, Escape para cerrarlo y volver a la fila.
        menu.addEventListener('keydown', (e) => {
            const items = [...menu.querySelectorAll('button')];
            const i = items.indexOf(document.activeElement);
            if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
                e.preventDefault();
                const next = e.key === 'ArrowDown' ? (i + 1) % items.length : (i - 1 + items.length) % items.length;
                items[next]?.focus();
            } else if (e.key === 'Escape' || e.key === 'Tab') {
                e.preventDefault();
                const row = mainRows().find(r => r.dataset.path === selected);
                closeMenu();
                row?.focus();
            }
        });
        document.addEventListener('mousedown', (e) => {
            if (menuPath !== null && !menu.contains(e.target)) closeMenu();
        });
        document.addEventListener('scroll', closeMenu, true);
        window.addEventListener('resize', closeMenu);

        // Arrastrar y soltar para mover. Solo mueve elementos del propio explorador;
        // subir archivos desde el sistema no está soportado por el protocolo de arrastre.
        list.addEventListener('dragstart', (e) => {
            const row = e.target.closest('.fx-row-main');
            if (!row) return;
            e.dataTransfer.setData('text/plain', row.dataset.path);
            e.dataTransfer.effectAllowed = 'move';
        });
        container.addEventListener('dragover', (e) => {
            if (isFileDrag(e)) return; // archivos del sistema: los recoge la zona de subida
            const zone = e.target.closest('[data-drop-folder]');
            if (!zone) return;
            e.preventDefault();
            e.dataTransfer.dropEffect = 'move';
            zone.classList.add('is-drop');
        });
        container.addEventListener('dragleave', (e) => {
            e.target.closest?.('[data-drop-folder]')?.classList.remove('is-drop');
        });
        container.addEventListener('drop', (e) => {
            const zone = e.target.closest('[data-drop-folder]');
            if (!zone) return;
            e.preventDefault();
            zone.classList.remove('is-drop');
            moveInto(e.dataTransfer.getData('text/plain'), zone.dataset.dropFolder);
        });
    }

    // ---------- Carga ----------

    async function listFiles() {
        if (!currentServerId) return;
        try {
            await apiListFiles(currentServerId, scope);
        } catch (e) {
            toastError(e, 'No se pudo cargar el árbol de archivos');
        }
    }

    function setServerId(id) {
        currentServerId = id;
        folder = ROOT;
        selected = null;
        filter = '';
        tree = null;
        closeEditor();
        closeMenu();
        if (ui) ui.search.value = '';
        renderAll();
    }

    function render(files) {
        tree = files ?? [];
        if (folder !== ROOT && !findNode(tree, folder)) folder = ROOT;
        renderAll();
    }

    function renderFileContent(data) {
        if (data.id !== currentServerId || data.path !== openFile) return;
        const editor = el(ids.fileEditor);
        const saveBtn = el(ids.btnSaveFile);
        if (!editor || !saveBtn) return;
        if (data.content === null) {
            editor.value = 'Este es un archivo binario (.jar, .zip) y no se puede editar.';
            editor.disabled = true;
            saveBtn.disabled = true;
        } else {
            editor.value = data.content;
            editor.disabled = false;
            saveBtn.disabled = false;
            dirty = false;
        }
    }

    // Sube los archivos a la carpeta actual, uno a uno (codificados en base64).
    async function uploadFiles(files) {
        const targetFolder = folder;
        const total = files.length;
        for (const file of files) {
            const base64 = await readAsBase64(file);
            await apiUploadFile(currentServerId, file.name, base64, targetFolder, scope);
        }
        toastSuccess(`${total} archivo(s) subido(s) con éxito.`);
        listFiles();
    }

    function readAsBase64(file) {
        return new Promise((resolve, reject) => {
            const reader = new FileReader();
            reader.onerror = () => reject(reader.error);
            reader.onload = () => resolve(reader.result.split(',')[1]);
            reader.readAsDataURL(file);
        });
    }

    function syncUploadButton() {
        const btn = el(ids.btnUpload);
        const input = el(ids.uploadInput);
        if (btn && input) btn.disabled = input.files.length === 0;
    }

    function init() {
        ui = buildBrowser();
        if (ui) wireBrowser();

        const btnRefreshTree = el(ids.btnRefreshTree);
        if (btnRefreshTree) btnRefreshTree.onclick = () => listFiles();

        const editor = el(ids.fileEditor);
        if (editor) editor.addEventListener('input', () => { dirty = true; });

        const btnSaveFile = el(ids.btnSaveFile);
        if (btnSaveFile) {
            withGuard(btnSaveFile, async () => {
                if (openFile === null) return;
                const content = el(ids.fileEditor).value;
                await apiWriteFile(currentServerId, openFile, content, scope);
                dirty = false;
            }, 'Guardando...');
        }

        const btnDeleteFile = el(ids.btnDeleteFile);
        if (btnDeleteFile) {
            btnDeleteFile.onclick = () => { if (openFile !== null) trash(openFile); };
        }

        const fileInput = el(ids.uploadInput);
        if (fileInput) {
            fileInput.addEventListener('change', syncUploadButton);
        }

        const btnUpload = el(ids.btnUpload);
        if (btnUpload) {
            withGuard(btnUpload, async () => {
                const input = el(ids.uploadInput);
                if (!input || input.files.length === 0) return void toastWarning('Selecciona al menos un archivo.');
                await uploadFiles(Array.from(input.files));
                input.value = '';
                syncUploadButton();
            }, 'Subiendo...');
            syncUploadButton();
        }

        // Zona de arrastrar y soltar: sube directamente a la carpeta actual.
        const dropZone = el(ids.dropZone);
        if (dropZone) {
            dropZone.addEventListener('dragenter', (e) => {
                if (!isFileDrag(e)) return;
                e.preventDefault();
                dropZone.classList.add('is-drop');
            });
            dropZone.addEventListener('dragover', (e) => {
                if (!isFileDrag(e)) return;
                e.preventDefault();
                e.dataTransfer.dropEffect = 'copy';
            });
            dropZone.addEventListener('dragleave', (e) => {
                if (!dropZone.contains(e.relatedTarget)) dropZone.classList.remove('is-drop');
            });
            dropZone.addEventListener('drop', async (e) => {
                if (!isFileDrag(e)) return;
                e.preventDefault();
                dropZone.classList.remove('is-drop');
                const files = Array.from(e.dataTransfer.files);
                if (files.length === 0) return;
                try {
                    await uploadFiles(files);
                } catch (err) {
                    toastError(err, 'No se pudo subir el archivo');
                }
            });
        }

        const btnCreateDir = el(ids.btnCreateDir);
        if (btnCreateDir) {
            withGuard(btnCreateDir, async () => {
                const where = folder === ROOT ? '/ (Raíz)' : folder;
                const folderName = await showPrompt(`Se creará dentro de '${where}'.`, 'Nueva carpeta');
                if (!folderName) return;
                if (!validName(folderName)) {
                    return void toastWarning('El nombre de la carpeta no puede contener barras ni ser "." o "..".');
                }
                if (siblingExists(folder, folderName)) {
                    return void toastWarning(`Ya existe "${folderName}" en esta carpeta.`);
                }
                await apiCreateDirectory(currentServerId, joinPath(folder, folderName), scope);
                scheduleReload();
            });
        }

        const btnDeleteDir = el(ids.btnDeleteDir);
        if (btnDeleteDir) {
            btnDeleteDir.onclick = () => {
                if (folder === ROOT) return void toastWarning('No puedes mover la carpeta raíz a la papelera.');
                trash(folder);
            };
        }

        renderAll();
    }

    return { init, setServerId, listFiles, render, renderFileContent };
}
