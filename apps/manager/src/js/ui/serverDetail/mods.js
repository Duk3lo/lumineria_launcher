import {
    addMod, removeMod, uploadMod, uploadDroppedJars, publishModpack, syncPackToServer,
    listPackwizMods, verifyPackwizDependencies, unpublishModpack, deleteFile, changePackwizModSide,
} from '../../features/actions.js';
import { showConfirm } from '../confirmModal.js';
import { toastWarning, toastError } from '../toast.js';
import { withGuard } from '../guard.js';
import { readFileAsBase64 } from '../../utils/readFile.js';
import { listen, invoke } from '../../core/tauri.js';
import { current } from '../../core/appState.js';
import { h } from '../../utils/dom.js';
import { icon, iconText } from '../../core/icons.js';
import { CONN, currentConnection } from '../connectionState.js';
import { safeHttpsUrl } from '../../utils/safeUrl.js';
import { initDiscover, setInstalledMods } from './discover.js';
import { initDropZones, takeDropFolder, autoFolder, isDroppable } from './dropZones.js';

// Evento que emite el manager (lib.rs) cuando se suelta algo en la ventana.
const JARS_DROPPED_EVENT = 'jars-dropped';

function emptyNote(text) {
    return h('p', { style: 'color: #6c7086; text-align: center; margin: 20px 0;' }, text);
}

// Solo con conexión y con la pestaña de mods de un servidor abierto.
function onJarsDropped(paths, readFolder) {
    const pane = document.getElementById('tab-packwiz');
    const detail = document.getElementById('view-server-detail');
    const onModsTab = !!pane && !pane.classList.contains('hidden')
        && !!detail && !detail.classList.contains('hidden');
    if (!onModsTab || !current.id || currentConnection() !== CONN.CONNECTED) return;

    const files = paths.filter(isDroppable);
    if (files.length === 0) return void toastWarning("Solo se pueden soltar .jar, .zip y archivos de configuración (.json, .txt, .toml…).");
    if (files.length < paths.length) {
        toastWarning(`Se ignoran ${paths.length - files.length} archivo(s) de un tipo no admitido.`);
    }
    // Si se soltó sobre una sección, va a esa carpeta; si no, se elige según el tipo de archivo.
    const zone = takeDropFolder();
    let fallback = null;
    if (!zone) {
        fallback = readFolder();
        if (fallback === null) return;
    }
    const byFolder = new Map();
    for (const path of files) {
        const name = path.split(/[\\/]/).pop();
        const folder = zone || autoFolder(name, fallback);
        if (!byFolder.has(folder)) byFolder.set(folder, []);
        byFolder.get(folder).push(path);
    }
    (async () => {
        for (const [folder, list] of byFolder) await uploadDroppedJars(current.id, list, folder);
    })().catch(err => toastError(err, "No se pudieron subir los archivos"));
}

export function initModsTab() {
    initDiscover();
    initDropZones();

    const btnClearConsole = document.getElementById('btn-clear-pw-console');
    if (btnClearConsole) {
        btnClearConsole.onclick = () => {
            const consoleEl = document.getElementById('packwiz-console');
            if (consoleEl) consoleEl.textContent = 'Esperando comandos...';
        };
    }

    const categorySelect = document.getElementById('pw-add-category');
    const categoryCustomInput = document.getElementById('pw-add-category-custom');
    if (categorySelect && categoryCustomInput) {
        categorySelect.addEventListener('change', () => {
            categoryCustomInput.classList.toggle('hidden', categorySelect.value !== 'custom');
        });
    }

    const uploadCategorySelect = document.getElementById('pw-upload-custom-category');
    const uploadCategoryCustomInput = document.getElementById('pw-upload-custom-category-custom');
    if (uploadCategorySelect && uploadCategoryCustomInput) {
        uploadCategorySelect.addEventListener('change', () => {
            uploadCategoryCustomInput.classList.toggle('hidden', uploadCategorySelect.value !== 'custom');
        });
    }

    const btnAdd = document.getElementById('btn-pw-add');
    if (btnAdd) {
        withGuard(btnAdd, async () => {
            const query = document.getElementById('pw-add-input').value.trim();
            if (!query) return;
            let category = categorySelect ? categorySelect.value : 'auto';
            if (category === 'custom') {
                const custom = categoryCustomInput ? categoryCustomInput.value.trim() : '';
                if (!custom) return void toastWarning("Escribe el nombre de la carpeta personalizada.");
                category = custom;
            }
            await addMod(current.id, query, category);
        }, 'Añadiendo...');
    }

    // Carpeta elegida para las subidas; null si la personalizada está vacía.
    const readUploadFolder = () => {
        let folder = uploadCategorySelect ? uploadCategorySelect.value : 'mods';
        if (folder === 'custom') {
            const custom = uploadCategoryCustomInput ? uploadCategoryCustomInput.value.trim() : '';
            if (!custom) {
                toastWarning("Escribe el nombre de la carpeta personalizada.");
                return null;
            }
            folder = custom;
        }
        return folder;
    };

    listen(JARS_DROPPED_EVENT, (event) => onJarsDropped(event.payload, readUploadFolder))
        .catch(err => toastError(err, "No se pudo activar el arrastre de mods"));

    const btnUploadCustom = document.getElementById('btn-pw-upload-custom');
    if (btnUploadCustom) {
        withGuard(btnUploadCustom, async () => {
            const fileInput = document.getElementById('pw-upload-custom');
            if (!fileInput || fileInput.files.length === 0) return void toastWarning("Selecciona un archivo para subir");
            const file = fileInput.files[0];

            const folder = readUploadFolder();
            if (folder === null) return;

            await uploadMod(current.id, file.name, await readFileAsBase64(file), folder, "packwiz");
            fileInput.value = "";
        }, 'Subiendo...');
    }

    const btnRemove = document.getElementById('btn-pw-remove');
    if (btnRemove) {
        withGuard(btnRemove, async () => {
            const query = document.getElementById('pw-remove-input').value.trim();
            if (query) await removeMod(current.id, query);
        }, 'Eliminando...');
    }

    const btnSyncServer = document.getElementById('btn-pw-sync-server');
    if (btnSyncServer) {
        withGuard(btnSyncServer, async () => {
            const ok = await showConfirm(
                `Esto va a:\n• Sincronizar los mods/plugins actuales del pack directamente en este servidor\n• Reiniciar el servidor si estaba corriendo\n\nNO publica nada para los clientes ni toca el modpack público.\n\n¿Continuar?`,
                'Sincronizar solo con el Servidor'
            );
            if (!ok) return;
            await syncPackToServer(current.id);
        }, 'Sincronizando...');
    }

    const btnQuickPublish = document.getElementById('btn-pw-publish-quick');
    if (btnQuickPublish) {
        btnQuickPublish.textContent = 'Revisar publicación';
        btnQuickPublish.onclick = () => document.getElementById('tab-btn-publish').click();
    }

    const btnPublish = document.getElementById('btn-pw-publish');
    const visible = document.getElementById('pw-visible');
    visible.onchange = () => {
        document.getElementById('pw-publish-featured').disabled = !visible.checked;
        document.getElementById('pw-intent').textContent = visible.checked
            ? 'Al publicar se actualizará la carpeta indicada en el destino configurado.'
            : 'Al aplicar se retirará la publicación de esta carpeta. El borrador local se conserva.';
        btnPublish.textContent = visible.checked ? 'Publicar' : 'Aplicar retirada';
    };
    if (btnPublish) {
        withGuard(btnPublish, async () => {
            const packKey = document.getElementById('pw-publish-input').value.trim();
            if (!packKey) return void toastWarning("Escribe el nombre de la carpeta destino (Ej: lumineria_1_21)");

            if (!/^[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}$/.test(packKey)) return toastWarning('Usá letras, números, guion o guion bajo.');
            if (!visible.checked) {
                if (await showConfirm(`¿Retirar la publicación de ${packKey}? Se conservará la copia local.`, 'Retirar del catálogo')) await unpublishModpack(current.id, packKey);
                return;
            }
            const imageInput = document.getElementById('pw-publish-image');
            const file = imageInput && imageInput.files.length > 0 ? imageInput.files[0] : null;

            // Solo se envía lo que el usuario tocó; lo demás se conserva en el catálogo.
            const featuredEl = document.getElementById('pw-publish-featured');
            const addressEl = document.getElementById('pw-publish-server-address');
            const portEl = document.getElementById('pw-publish-server-port');
            const featured = featuredEl?.dataset.touched ? !!featuredEl.checked : null;
            const serverTouched = !!(addressEl?.dataset.touched || portEl?.dataset.touched);
            const address = document.getElementById('pw-publish-server-address')?.value.trim() || '';
            const portRaw = document.getElementById('pw-publish-server-port')?.value.trim() || '';
            const port = portRaw ? Number(portRaw) : 25565;
            if (address && !/^[A-Za-z0-9_][A-Za-z0-9._-]*$/.test(address)) {
                return void toastWarning("La dirección del servidor solo admite letras, números, punto y guion.");
            }
            if (!Number.isInteger(port) || port < 1 || port > 65535) {
                return void toastWarning("El puerto debe estar entre 1 y 65535.");
            }
            const destination = document.getElementById('pub-dest-text').textContent;
            const changes = [featured === null ? '' : featured ? 'Destacar' : 'Quitar destacado', serverTouched ? (address || 'Sin servidor') : '', file?.name].filter(Boolean);
            if (!await showConfirm([packKey, current.type + ' · Minecraft ' + current.mcVersion, destination, ...changes].filter(Boolean).join('\n'), 'Confirmar publicación')) return;
            let server = null; // conservar
            if (serverTouched) server = address ? { set: { address, port } } : 'clear';

            let image = null;
            if (file) image = { filename: file.name, data_base64: await readFileAsBase64(file) };
            const bridge = document.getElementById('pw-bridge');
            await publishModpack(current.id, packKey, image, featured, server, bridge.disabled ? null : bridge.value || null);
            bridge.value = '';
            if (file) imageInput.value = "";
            for (const el of [featuredEl, addressEl, portEl]) if (el) delete el.dataset.touched;
        });
        for (const id of ['pw-publish-featured', 'pw-publish-server-address', 'pw-publish-server-port']) {
            const el = document.getElementById(id);
            el?.addEventListener('input', () => { el.dataset.touched = '1'; });
        }
    }

    const btnUnpublish = document.getElementById('btn-pw-unpublish');
    if (btnUnpublish) {
        withGuard(btnUnpublish, async () => {
            const packKey = document.getElementById('pw-publish-input').value.trim();
            if (!packKey) return void toastWarning("Escribe el nombre de la carpeta a quitar.");
            const ok = await showConfirm(`¿Dejar de publicar '${packKey}'?\nLos jugadores ya no podrán descargar este modpack.`, 'Despublicar modpack');
            if (ok) await unpublishModpack(current.id, packKey);
        });
    }

    const btnVerifyDeps = document.getElementById('btn-pw-verify-deps');
    if (btnVerifyDeps) {
        btnVerifyDeps.onclick = () => verifyPackwizDependencies(current.id);
    }

    const btnRefreshMods = document.getElementById('btn-pw-refresh-list');
    if (btnRefreshMods) {
        btnRefreshMods.onclick = () => listPackwizMods(current.id);
    }
}

// `icon` es el id del sprite Lucide (ver core/icons.js).
const CATEGORY_META = {
    mods: { icon: 'puzzle', label: 'Mods', color: '#cba6f7' },
    resourcepacks: { icon: 'file', label: 'Texturas', color: '#fab387' },
    shaderpacks: { icon: 'palette', label: 'Shaders', color: '#f9e2af' },
    config: { icon: 'settings', label: 'Config', color: '#94e2d5' },
    plugins: { icon: 'puzzle', label: 'Plugins', color: '#89b4fa' },
    root: { icon: 'file', label: 'Raíz', color: '#cdd6f4' },
};
function categoryMeta(category) {
    return CATEGORY_META[category] || { icon: 'folder', label: category, color: '#a6adc8' };
}
let pwActiveFilter = 'all';

// Hosts a los que se permite abrir enlaces desde la lista de mods, y CDN de iconos.
const EXTERNAL_HOSTS = ['modrinth.com', 'www.curseforge.com', 'github.com'];
const ICON_HOSTS = ['cdn.modrinth.com'];

function openExternalLink(raw) {
    const url = safeHttpsUrl(raw, EXTERNAL_HOSTS);
    if (!url) return void toastWarning("Enlace no permitido.");
    invoke('plugin:shell|open', { path: url })
        .catch(err => toastError(err, "No se pudo abrir el enlace"));
}

// Icono del mod (32x32). Si no hay URL válida o la carga falla, muestra el icono de respaldo.
function modIconNode(mod) {
    const fallback = () => h('span', {
        className: 'pw-mod-icon pw-mod-icon--fallback', 'aria-hidden': 'true',
    }, icon('puzzle', { size: 18 }));

    const src = safeHttpsUrl(mod.icon_url, ICON_HOSTS);
    if (!src) return fallback();
    const img = h('img', {
        className: 'pw-mod-icon', src, width: 32, height: 32, alt: '',
        loading: 'lazy', referrerpolicy: 'no-referrer',
    });
    img.onerror = () => img.replaceWith(fallback());
    return img;
}

export function renderPackwizMods(mods) {
    const container = document.getElementById('pw-mods-list-container');
    const filterBar = document.getElementById('pw-category-filters');
    if (!container) return;
    setInstalledMods(mods);

    if (!mods || mods.length === 0) {
        if (filterBar) filterBar.replaceChildren();
        container.replaceChildren(emptyNote('No hay archivos en este pack todavía. ¡Prueba agregando uno!'));
        return;
    }

    if (filterBar) {
        const categories = [...new Set(mods.map(m => m.category))].sort();
        if (pwActiveFilter !== 'all' && !categories.includes(pwActiveFilter)) pwActiveFilter = 'all';
        const pill = (cat, text, activeStyle) => {
            const btn = h('button', {
                className: 'secondary-btn pw-filter-pill',
                style: `padding:4px 12px; font-size:0.8em; ${pwActiveFilter === cat ? activeStyle : ''}`,
            }, text);
            btn.onclick = () => { pwActiveFilter = cat; renderPackwizMods(mods); };
            return btn;
        };
        const pills = [pill('all', `Todos (${mods.length})`, 'background:#a6e3a1;color:#11111b;')];
        for (const cat of categories) {
            const meta = categoryMeta(cat);
            const count = mods.filter(m => m.category === cat).length;
            pills.push(pill(cat, iconText(meta.icon, `${meta.label} (${count})`), `background:${meta.color};color:#11111b;`));
        }
        filterBar.replaceChildren(...pills);
    }

    const visible = pwActiveFilter === 'all' ? mods : mods.filter(m => m.category === pwActiveFilter);
    if (visible.length === 0) {
        container.replaceChildren(emptyNote('Nada en esta categoría todavía.'));
        return;
    }

    const headStyle = 'padding: 8px;';
    const thead = h('thead', {},
        h('tr', { style: 'border-bottom: 2px solid #313244; color: #a6adc8;' },
            h('th', { style: headStyle, 'aria-label': 'Icono' }),
            h('th', { style: headStyle }, 'Tipo'),
            h('th', { style: headStyle }, 'Nombre de Archivo / Recurso'),
            h('th', { style: `${headStyle} text-align: right;` }, 'Lado (Side)'),
            h('th', { style: `${headStyle} text-align: center;` }, 'Acciones'),
        ),
    );
    const tbody = h('tbody', {}, visible.map(renderPackwizModRow));
    container.replaceChildren(
        h('table', { style: 'width: 100%; border-collapse: collapse; text-align: left; font-size: 0.9em; color: #cdd6f4;' }, thead, tbody),
    );
}

function renderPackwizModRow(mod) {
    const side = mod.side || 'both';
    const sideSelect = h('select', {
        className: 'mod-side-select',
        style: 'background: #1e1e2e; color: #cdd6f4; border: 1px solid #45475a; border-radius: 4px; padding: 4px; font-size: 0.8rem; cursor: pointer;',
    },
        h('option', { value: 'both', selected: side === 'both' }, 'Ambos'),
        h('option', { value: 'client', selected: side === 'client' }, 'Solo Cliente'),
        h('option', { value: 'server', selected: side === 'server' }, 'Solo Servidor'),
    );
    sideSelect.addEventListener('change', async (e) => {
        e.target.disabled = true;
        try {
            await changePackwizModSide(current.id, mod.toml_path, e.target.value);
        } catch (err) {
            toastError(err, "No se pudo cambiar el lado del mod");
            e.target.disabled = false;
        }
    });

    // Si es un .toml de metadata real de packwiz (name+filename), se borra con "packwiz remove".
    // Si es un archivo suelto (config, texto, jar subido a mano), se borra como archivo normal.
    const isMeta = mod.toml_path.toLowerCase().endsWith('.toml') && mod.toml_path !== mod.filename;
    const deleteBtn = h('button', {
        className: 'secondary-btn pw-mod-delete-btn',
        title: 'Mover a la papelera', 'aria-label': `Mover ${mod.name} a la papelera`,
        style: 'min-width:40px; min-height:32px; color:#f38ba8; border-color:#f38ba8; padding:4px 10px; font-size:0.85em;',
    }, icon('trash'));
    deleteBtn.onclick = async () => {
        const ok = await showConfirm(`¿Mover '${mod.name}' a la papelera?`, 'Mover mod a la papelera', { danger: true, confirmLabel: 'Mover a la papelera' });
        if (!ok) return;

        deleteBtn.disabled = true;
        try {
            if (isMeta) {
                const fileName = mod.toml_path.split('/').pop();
                const slug = fileName.replace(/\.pw\.toml$/i, '').replace(/\.toml$/i, '');
                await removeMod(current.id, slug);
            } else {
                await deleteFile(current.id, mod.toml_path, 'packwiz');
            }
        } catch (err) {
            toastError(err, "No se pudo mover a la papelera");
        } finally {
            deleteBtn.disabled = false;
        }
    };

    const websiteUrl = safeHttpsUrl(mod.website, EXTERNAL_HOSTS);
    const linkBtn = websiteUrl ? h('button', {
        className: 'secondary-btn pw-mod-link-btn',
        title: 'Abrir página del mod', 'aria-label': `Abrir la página de ${mod.name}`,
    }, icon('external-link')) : null;
    if (linkBtn) linkBtn.onclick = () => openExternalLink(websiteUrl);

    const meta = categoryMeta(mod.category);
    return h('tr', { style: 'border-bottom: 1px solid #313244;' },
        h('td', { className: 'pw-mod-icon-cell' }, modIconNode(mod)),
        h('td', { style: 'padding: 8px; font-weight: bold;' },
            h('span', { style: `color: ${meta.color};` }, iconText(meta.icon, meta.label)),
        ),
        h('td', { style: 'padding: 8px; color: #cdd6f4;' },
            h('div', { style: 'font-weight: bold; color: #f5c2e7;' }, mod.name),
            h('div', { style: 'font-family: monospace; font-size: 0.8rem; color: #6c7086;' }, mod.filename),
        ),
        h('td', { style: 'padding: 8px; text-align: right;' }, sideSelect),
        h('td', { style: 'padding: 8px; text-align: center; white-space: nowrap;' }, linkBtn, deleteBtn),
    );
}
