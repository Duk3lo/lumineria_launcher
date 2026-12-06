import { openServerFolder, listPackwizFiles } from '../../features/actions.js';
import { createFileExplorer } from '../../features/fileExplorer.js';
import { current } from '../../core/appState.js';
import { consumePackToml } from './publish.js';


const packwizExplorer = createFileExplorer({
    scope: "packwiz",
    ids: {
        tree: 'pw-file-tree', selectedPath: 'pw-selected-path',
        folderPanel: 'pw-folder-panel', filePanel: 'pw-file-panel',
        uploadInput: 'pw-upload-input', btnUpload: 'btn-pw-upload',
        btnCreateDir: 'btn-pw-create-dir', btnDeleteDir: 'btn-pw-delete-dir',
        fileEditor: 'pw-file-editor', btnSaveFile: 'btn-pw-save-file',
        btnDeleteFile: 'btn-pw-delete-file', btnRefreshTree: 'btn-pw-refresh-tree',
        dropZone: 'pw-drop-zone',
    },
});

const serverExplorer = createFileExplorer({
    scope: "server_root",
    ids: {
        tree: 'sv-file-tree', selectedPath: 'sv-selected-path',
        folderPanel: 'sv-folder-panel', filePanel: 'sv-file-panel',
        uploadInput: 'sv-upload-input', btnUpload: 'btn-sv-upload',
        btnCreateDir: 'btn-sv-create-dir', btnDeleteDir: 'btn-sv-delete-dir',
        fileEditor: 'sv-file-editor', btnSaveFile: 'btn-sv-save-file',
        btnDeleteFile: 'btn-sv-delete-file', btnRefreshTree: 'btn-sv-refresh-tree',
        dropZone: 'sv-drop-zone',
    },
});

export function handleFilesListEvent(data) {
    if (data.id !== current.id) return;
    if (data.scope === "packwiz") packwizExplorer.render(data.files);
    else if (data.scope === "server_root") serverExplorer.render(data.files);
}

export function handleFileContentEvent(data) {
    if (consumePackToml(data)) return;
    if (data.scope === "packwiz") packwizExplorer.renderFileContent(data);
    else if (data.scope === "server_root") serverExplorer.renderFileContent(data);
}

// Vuelve a pedir los árboles (p. ej. tras restaurar algo de la papelera).
export function refreshExplorers() {
    packwizExplorer.listFiles();
    serverExplorer.listFiles();
}

// Muestra el ámbito elegido (modpack o servidor) y sincroniza el estado del control segmentado.
function setScope(packwiz) {
    const btnPackwiz = document.getElementById('btn-explorer-packwiz');
    const btnServer = document.getElementById('btn-explorer-server');
    const panelPackwiz = document.getElementById('explorer-panel-packwiz');
    const panelServer = document.getElementById('explorer-panel-server');
    for (const [btn, panel, on] of [[btnPackwiz, panelPackwiz, packwiz], [btnServer, panelServer, !packwiz]]) {
        btn?.classList.toggle('active', on);
        btn?.setAttribute('aria-pressed', String(on));
        panel?.classList.toggle('hidden', !on);
    }
}

export function initFilesTab() {
    packwizExplorer.init();
    serverExplorer.init();

    const btnExplorerPackwiz = document.getElementById('btn-explorer-packwiz');
    const btnExplorerServer = document.getElementById('btn-explorer-server');

    if (btnExplorerPackwiz && btnExplorerServer) {
        btnExplorerPackwiz.addEventListener('click', () => setScope(true));

        btnExplorerServer.addEventListener('click', () => {
            setScope(false);
            // Carga (o recarga) recién al entrar a esta sub-pestaña
            serverExplorer.setServerId(current.id);
            serverExplorer.listFiles();
        });
    }

    const btnSvOpenOs = document.getElementById('btn-sv-open-os');
    if (btnSvOpenOs) btnSvOpenOs.onclick = () => openServerFolder(current.id);

    const btnRefreshTree = document.getElementById('btn-pw-refresh-tree');
    if (btnRefreshTree) btnRefreshTree.onclick = () => listPackwizFiles(current.id);
}

// Al abrir un servidor: apunta los exploradores a él y muestra el que corresponde.
export function showFilesFor(server, isVelocity) {
    packwizExplorer.setServerId(server.id);
    serverExplorer.setServerId(server.id);

    const btnExplorerPackwiz = document.getElementById('btn-explorer-packwiz');

    if (isVelocity) {
        btnExplorerPackwiz?.classList.add('hidden');
        setScope(false);
        serverExplorer.listFiles();
    } else {
        btnExplorerPackwiz?.classList.remove('hidden');
        setScope(true);
        packwizExplorer.listFiles();
    }
}
