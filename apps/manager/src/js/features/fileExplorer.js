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
import { h } from '../utils/dom.js';

// ids: { tree, selectedPath, folderPanel, filePanel, uploadInput, btnUpload,
//        btnCreateDir, btnDeleteDir, fileEditor, btnSaveFile, btnDeleteFile, btnRefreshTree }
export function createFileExplorer({ scope, ids }) {
    let currentServerId = null;
    let currentSelectedPath = ".";
    let lastTree = [];
    // 👇 NUEVO: qué carpetas están "abiertas". La raíz arranca abierta para que
    // se vea algo apenas se carga; todo lo demás arranca cerrado (no se muestra
    // el árbol completo de una, como pediste).
    let expandedPaths = new Set(["."]);

    const el = (id) => document.getElementById(id);

    function setServerId(id) {
        currentServerId = id;
        currentSelectedPath = ".";
        expandedPaths = new Set(["."]); // 👈 reset del estado al cambiar de servidor
        const pathEl = el(ids.selectedPath);
        if (pathEl) pathEl.innerText = "/ (Raíz)";
        const folderPanel = el(ids.folderPanel);
        const filePanel = el(ids.filePanel);
        if (folderPanel) { folderPanel.style.display = 'flex'; folderPanel.classList.remove('hidden'); }
        if (filePanel) { filePanel.style.display = 'none'; filePanel.classList.add('hidden'); }
    }

    async function listFiles() {
        if (currentServerId) await apiListFiles(currentServerId, scope);
    }

    function toggleExpanded(path) {
        if (expandedPaths.has(path)) expandedPaths.delete(path);
        else expandedPaths.add(path);
    }

    function render(files) {
        lastTree = files;
        const container = el(ids.tree);
        if (!container) return;

        const rootExpanded = expandedPaths.has(".");

        // Los nombres de fichero vienen del servidor: se insertan como texto.
        const bulletSpan = (bullet, extraStyle = '') =>
            h('span', { style: `display:inline-block; width:12px; text-align:center;${extraStyle}` }, bullet);

        const rootItem = h('li', { style: 'margin: 2px 0;' },
            h('div', {
                className: `tree-node ${currentSelectedPath === '.' ? 'selected' : ''}`,
                dataset: { path: '.', isdir: 'true' },
                style: 'cursor: pointer; padding: 6px; border-radius: 4px; display: flex; align-items: center; gap: 8px; color: #a6e3a1; font-weight: bold;',
            }, bulletSpan(rootExpanded ? '▾' : '▸'), ' 🏠 / (Raíz)'),
        );

        function drawNodes(nodes) {
            const list = h('ul', { style: 'list-style: none; padding-left: 20px; border-left: 1px solid #45475a; margin: 0;' });
            for (const file of nodes) {
                const icon = file.is_dir ? '📁' : '📄';
                const color = file.is_dir ? '#89b4fa' : '#cdd6f4';
                const isSelected = currentSelectedPath === file.path;
                const isExpanded = file.is_dir && expandedPaths.has(file.path);
                // 👇 la "viñeta": ▸ cerrado / ▾ abierto para carpetas, punto fijo para archivos
                const bullet = file.is_dir ? (isExpanded ? '▾' : '▸') : '·';

                const item = h('li', { style: 'margin: 2px 0;' },
                    h('div', {
                        className: `tree-node ${isSelected ? 'selected' : ''}`,
                        dataset: { path: file.path, isdir: String(file.is_dir) },
                        style: `cursor: pointer; padding: 4px; border-radius: 4px; display:flex; align-items:center; gap:5px; color: ${color};`,
                    }, bulletSpan(bullet, ' color:#6c7086;'), ` ${icon} ${file.name}`),
                );
                // Solo dibujamos los hijos si la carpeta está expandida
                if (file.is_dir && isExpanded && file.children && file.children.length > 0) {
                    item.append(drawNodes(file.children));
                }
                list.append(item);
            }
            return list;
        }

        const tree = h('ul', { style: 'list-style: none; padding-left: 10px; margin: 0;' }, rootItem);
        if (rootExpanded) {
            tree.append(drawNodes(files));
        }
        container.replaceChildren(tree);

        container.querySelectorAll('.tree-node').forEach(node => {
            const nodePath = node.dataset.path;
            const nodeIsDir = node.dataset.isdir === "true";

            if (nodePath !== ".") {
                node.setAttribute('draggable', 'true');
                node.addEventListener('dragstart', (e) => {
                    e.stopPropagation();
                    e.dataTransfer.setData('text/plain', nodePath);
                    e.dataTransfer.effectAllowed = 'move';
                });
            }
            if (nodeIsDir) {
                node.addEventListener('dragover', (e) => {
                    e.preventDefault();
                    e.dataTransfer.dropEffect = 'move';
                    node.style.background = 'rgba(166, 227, 161, 0.15)';
                });
                node.addEventListener('dragleave', () => { node.style.background = ''; });
                node.addEventListener('drop', async (e) => {
                    e.preventDefault();
                    e.stopPropagation();
                    node.style.background = '';
                    const sourcePath = e.dataTransfer.getData('text/plain');
                    if (!sourcePath || sourcePath === nodePath) return;
                    if (nodePath !== "." && (nodePath === sourcePath || nodePath.startsWith(sourcePath + "/"))) {
                        return void toastWarning("No puedes mover una carpeta dentro de sí misma.");
                    }
                    const fileName = sourcePath.split('/').pop();
                    const destPath = nodePath === "." ? fileName : `${nodePath}/${fileName}`;
                    if (destPath === sourcePath) return;
                    try {
                        await apiMoveFile(currentServerId, sourcePath, destPath, scope);
                        if (currentSelectedPath === sourcePath) {
                            currentSelectedPath = ".";
                            el(ids.selectedPath).innerText = "/ (Raíz)";
                            el(ids.folderPanel).style.display = 'flex';
                            el(ids.folderPanel).classList.remove('hidden');
                            el(ids.filePanel).style.display = 'none';
                            el(ids.filePanel).classList.add('hidden');
                        }
                        setTimeout(() => listFiles(), 500);
                    } catch (err) {
                        toastError(err, "No se pudo mover el elemento");
                    }
                });
            }

            node.addEventListener('click', (e) => {
                e.stopPropagation();
                currentSelectedPath = node.dataset.path;
                const isDir = node.dataset.isdir === "true";

                const pathEl = el(ids.selectedPath);
                if (pathEl) pathEl.innerText = currentSelectedPath === "." ? "/ (Raíz)" : `/${currentSelectedPath}`;

                const folderPanel = el(ids.folderPanel);
                const filePanel = el(ids.filePanel);
                const btnDeleteDir = el(ids.btnDeleteDir);

                if (isDir) {
                    // 👇 NUEVO: clic en una carpeta = abrir/cerrar (toggle)
                    toggleExpanded(currentSelectedPath);

                    folderPanel.classList.remove('hidden'); folderPanel.style.display = 'flex';
                    filePanel.classList.add('hidden'); filePanel.style.display = 'none';
                    if (btnDeleteDir) {
                        if (currentSelectedPath === ".") btnDeleteDir.classList.add('hidden');
                        else btnDeleteDir.classList.remove('hidden');
                    }
                } else {
                    folderPanel.classList.add('hidden'); folderPanel.style.display = 'none';
                    filePanel.classList.remove('hidden'); filePanel.style.display = 'flex';
                    const editor = el(ids.fileEditor);
                    if (editor) editor.value = "Cargando archivo...";
                    apiReadFile(currentServerId, currentSelectedPath, scope);
                }
                render(lastTree);
            });
        });
    }

    function renderFileContent(data) {
        if (data.id !== currentServerId || data.path !== currentSelectedPath) return;
        const editor = el(ids.fileEditor);
        const saveBtn = el(ids.btnSaveFile);
        if (!editor || !saveBtn) return;
        if (data.content === null) {
            editor.value = "⚠️ Este es un archivo binario (.jar, .zip) y no se puede editar.";
            editor.disabled = true;
            saveBtn.disabled = true;
            saveBtn.style.opacity = "0.5";
        } else {
            editor.value = data.content;
            editor.disabled = false;
            saveBtn.disabled = false;
            saveBtn.style.opacity = "1";
        }
    }

    function init() {
        const btnRefreshTree = el(ids.btnRefreshTree);
        if (btnRefreshTree) btnRefreshTree.onclick = () => listFiles();

        const btnSaveFile = el(ids.btnSaveFile);
        if (btnSaveFile) {
            withGuard(btnSaveFile, async () => {
                const content = el(ids.fileEditor).value;
                await apiWriteFile(currentServerId, currentSelectedPath, content, scope);
            }, '⏳ Guardando...');
        }

        const btnDeleteFile = el(ids.btnDeleteFile);
        if (btnDeleteFile) {
            withGuard(btnDeleteFile, async () => {
                const ok = await showConfirm(`¿Mover '${currentSelectedPath}' a la papelera?`, 'Mover archivo a la papelera', { danger: true, confirmLabel: 'Mover a la papelera' });
                if (!ok) return;
                await apiDeleteFile(currentServerId, currentSelectedPath, scope);
                currentSelectedPath = ".";
                el(ids.selectedPath).innerText = "/ (Raíz)";
                el(ids.folderPanel).style.display = 'flex';
                el(ids.folderPanel).classList.remove('hidden');
                el(ids.filePanel).style.display = 'none';
                el(ids.filePanel).classList.add('hidden');
                setTimeout(() => listFiles(), 500);
            });
        }

        const btnUpload = el(ids.btnUpload);
        if (btnUpload) {
            withGuard(btnUpload, async () => {
                const fileInput = el(ids.uploadInput);
                if (!fileInput || fileInput.files.length === 0) return void toastWarning("Selecciona al menos un archivo.");
                const targetFolder = currentSelectedPath;
                const totalFiles = fileInput.files.length;

                for (let i = 0; i < fileInput.files.length; i++) {
                    const file = fileInput.files[i];
                    const reader = new FileReader();
                    await new Promise((resolve) => {
                        reader.onload = async () => {
                            const base64 = reader.result.split(',')[1];
                            await apiUploadFile(currentServerId, file.name, base64, targetFolder, scope);
                            resolve();
                        };
                        reader.readAsDataURL(file);
                    });
                }
                fileInput.value = "";
                toastSuccess(`${totalFiles} archivo(s) subido(s) con éxito.`);
                listFiles();
            }, '⏳ Subiendo...');
        }

        const btnCreateDir = el(ids.btnCreateDir);
        if (btnCreateDir) {
            withGuard(btnCreateDir, async () => {
                const folderName = await showPrompt(`Se creará dentro de '${currentSelectedPath === "." ? "/ (Raíz)" : currentSelectedPath}'.`, 'Nueva carpeta');
                if (!folderName) return;
                if (folderName.includes("/") || folderName.includes("\\") || folderName.includes("..")) {
                    return void toastWarning("El nombre de la carpeta no puede contener barras ni \"..\".");
                }
                const targetPath = currentSelectedPath === "." ? folderName : `${currentSelectedPath}/${folderName}`;
                await apiCreateDirectory(currentServerId, targetPath, scope);
                setTimeout(() => listFiles(), 500);
            });
        }

        const btnDeleteDir = el(ids.btnDeleteDir);
        if (btnDeleteDir) {
            withGuard(btnDeleteDir, async () => {
                if (currentSelectedPath === ".") return void toastWarning("No puedes mover la carpeta raíz a la papelera.");
                const ok = await showConfirm(`¿Mover TODA la carpeta '${currentSelectedPath}' a la papelera?`, 'Mover carpeta a la papelera', { danger: true, confirmLabel: 'Mover a la papelera' });
                if (!ok) return;
                await apiDeleteFile(currentServerId, currentSelectedPath, scope);
                currentSelectedPath = ".";
                el(ids.selectedPath).innerText = "/ (Raíz)";
                setTimeout(() => listFiles(), 500);
            });
        }
    }

    return { init, setServerId, listFiles, render, renderFileContent };
}