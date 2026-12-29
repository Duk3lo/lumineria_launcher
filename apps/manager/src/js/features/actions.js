import { invoke } from '../core/tauri.js';
import { updateStatus } from '../ui/status.js';
import { STATE } from '../core/state.js';
import { showConfirm } from '../ui/confirmModal.js';
import { toastError, toastWarning } from '../ui/toast.js';

export async function invoke_ws_action(payload) {
    if (payload.type === "list_servers") await invoke('list_servers');
    if (payload.type === "create_server") {
        await invoke('create_server', { id: payload.id, config: payload.config });
    }
}

export async function sendAction(type, id) {
    updateStatus("Enviando comando " + type + "...", "#f9e2af");
    try {
        if (type === "start_server") await invoke('start_server', { id });
        if (type === "stop_server") await invoke('stop_server', { id });
        if (type === "kill_server") await invoke('kill_server', { id });
        if (type === "restart_server") await invoke('restart_server', { id });
        if (type === "recreate_container") await invoke('recreate_container', { id });
        if (type === "auto_update") {
            updateStatus("Actualizando compilación del motor...", "#fab387");
            await invoke('auto_update_server', { id });
        }
        return true;
    } catch (e) {
        const what = { start_server: 'arrancar', stop_server: 'detener', kill_server: 'forzar el apagado de', restart_server: 'reiniciar', recreate_container: 'recrear el contenedor de', auto_update: 'actualizar' }[type] || 'ejecutar la acción en';
        updateStatus("Error", "#f38ba8");
        toastError(e, `No se pudo ${what} el servidor`);
        return false;
    }
}

export async function moveFile(id, from, to, scope = "packwiz") {
    updateStatus("Moviendo archivo...", "#f9e2af");
    await invoke('move_packwiz_file', { id, from, to, scope });
}

export async function confirmDelete(id) {
    const confirmed = await showConfirm(
        `¿Mover el servidor '${id}' a la papelera?\nSe detiene y se quita su contenedor, pero los datos (mundos, plugins, logs) se conservan 30 días en la papelera, donde puedes restaurarlos.`,
        'Mover servidor a la papelera',
        { danger: true, confirmLabel: 'Mover a la papelera' }
    );
    if (!confirmed) return false;

    updateStatus("Moviendo servidor a la papelera...", "#f38ba8");
    try {
        await invoke('delete_server', { id });
        return true;
    } catch (e) {
        toastError(e, 'No se pudo mover el servidor a la papelera');
        return false;
    }
}

export async function openServerFolder(id) {
    if (STATE.selectedFolder) {
        // Corregido para que reconozca correctamente la barra invertida en Windows
        const sep = STATE.selectedFolder.includes('\\') ? '\\' : '/';
        const fullPath = STATE.selectedFolder + sep + id;
        try {
            await invoke('open_folder_in_os', { path: fullPath });
        } catch (e) {
            toastError(e, "No se pudo abrir la carpeta");
        }
    } else {
        toastWarning("Para abrir la carpeta debes estar conectado en 'Agente Local' con una carpeta elegida.");
    }
}

export async function addMod(id, query, category = "auto") {
    updateStatus("Añadiendo mod...", "#f9e2af");
    await invoke('add_mod_packwiz', { id, query, category });
}
export async function addDatapack(id, projectId) {
    updateStatus("Añadiendo datapack...", "#f9e2af");
    await invoke('add_datapack', { id, projectId });
}
export async function importModpack(id, projectId, versionId) {
    updateStatus("Importando modpack...", "#f9e2af");
    await invoke('import_modpack', { id, projectId, versionId });
}
export async function removeMod(id, query) {
    updateStatus("Quitando mod...", "#f9e2af");
    await invoke('remove_mod_packwiz', { id, query });
}
export async function uploadMod(id, filename, dataBase64, folder, scope = "packwiz") {
    updateStatus("Subiendo archivo...", "#f9e2af");
    await invoke('upload_mod_packwiz', { id, filename, dataBase64, folder, scope });
}
// `paths` vienen del evento de arrastre: el backend solo lee esas rutas.
export async function uploadDroppedJars(id, paths, folder) {
    updateStatus("Subiendo .jar arrastrados...", "#f9e2af");
    await invoke('upload_dropped_jars', { id, paths, folder });
}
export async function publishModpack(id, packKey, image = null, featured = null, server = null, bridge = null) {
    updateStatus("Publicando en VPS...", "#f9e2af");
    await invoke('publish_packwiz', { id, packKey, image, featured, server, bridge });
}

export async function unpublishModpack(id, packKey) {
    updateStatus("Quitando publicación...", "#f9e2af");
    await invoke('unpublish_packwiz', { id, packKey });
}

export async function verifyPackwizDependencies(id) {
    updateStatus("Verificando dependencias...", "#f9e2af");
    await invoke('verify_packwiz_dependencies', { id });
}

export async function listPackwizMods(id) {
    await invoke('list_packwiz_mods', { id });
}

export async function sendConsoleCommand(id, command) {
    if (!command) return;
    await invoke('send_console_command', { id, command });
}

export async function listPackwizFiles(id, scope = "packwiz") {
    await invoke('list_packwiz_files', { id, scope });
}

export async function readFile(id, path, scope = "packwiz") {
    await invoke('read_packwiz_file', { id, path, scope });
}
export async function writeFile(id, path, content, scope = "packwiz") {
    await invoke('write_packwiz_file', { id, path, content, scope });
}
export async function deleteFile(id, path, scope = "packwiz") {
    await invoke('delete_packwiz_file', { id, path, scope });
}
export async function createDirectory(id, path, scope = "packwiz") {
    await invoke('create_packwiz_directory', { id, path, scope });
}

export async function syncPackToServer(id) {
    updateStatus("Sincronizando mods con el servidor...", "#f9e2af");
    await invoke('sync_pack_to_server', { id });
}

export async function updateAllServer(id, loaderVersion, updateMods = true, updateEngine = true, force = false) {
    updateStatus("Actualizando servidor...", "#f9e2af");
    try {
        await invoke('update_server', { id, loaderVersion, updateMods, updateEngine, force });
    } catch (e) {
        toastError(e, 'No se pudo actualizar el servidor');
    }
}

export async function listVelocityPlugins(id) {
    await invoke('list_velocity_plugins', { id });
}
export async function addVelocityPlugin(id, source, value) {
    updateStatus("Añadiendo plugin...", "#f9e2af");
    await invoke('add_velocity_plugin', { id, source, value });
}
export async function removeVelocityPlugin(id, source, value) {
    updateStatus("Eliminando plugin...", "#f9e2af");
    await invoke('remove_velocity_plugin', { id, source, value });
}
export async function setVelocityMcVersionHint(id, mcVersion) {
    await invoke('set_velocity_mc_version_hint', { id, mcVersion: mcVersion || null });
}

export async function syncVelocityPluginsNow(id) {
    updateStatus("Actualizando plugins de Velocity...", "#f9e2af");
    await invoke('sync_velocity_plugins', { id });
}

export async function setMotd(id, motd) {
    await invoke('set_motd', { id, motd });
}

export async function setPort(id, port) {
    await invoke('set_port', { id, port });
}

export async function uploadServerIcon(id, dataBase64) {
    updateStatus("Subiendo ícono del servidor...", "#f9e2af");
    await invoke('upload_server_icon', { id, dataBase64 });
}

export async function setPublishConfigRemote(sshHost, remoteBase, domain, githubRepo, githubToken, githubSession = false) {
    updateStatus("Actualizando configuración de publicación...", "#f9e2af");
    await invoke('set_publish_config_remote', { sshHost, remoteBase, domain, githubRepo, githubToken, githubSession });
}

export async function getPublishConfigRemote() {
    await invoke('get_publish_config_remote');
}

export async function changePackwizModSide(id, tomlPath, side) {
    updateStatus("Cambiando lado del mod...", "#f9e2af");
    await invoke('change_packwiz_mod_side', { id, tomlPath, side });
}

export async function listTrash() {
    await invoke('list_trash');
}
export async function restoreTrash(id) {
    await invoke('restore_trash', { id });
}
export async function emptyTrash() {
    await invoke('empty_trash');
}
export async function deleteTrashItem(id) {
    await invoke('delete_trash_item', { id });
}

export async function listBackups(id) {
    await invoke('list_backups', { id });
}
export async function createBackup(id, name) {
    updateStatus("Creando copia del mundo...", "#f9e2af");
    await invoke('create_backup', { id, name });
}
export async function restoreBackup(id, name) {
    updateStatus("Restaurando el mundo...", "#f9e2af");
    await invoke('restore_backup', { id, name });
}
export async function deleteBackup(id, name) {
    updateStatus("Moviendo copia a la papelera...", "#f9e2af");
    await invoke('delete_backup', { id, name });
}

window.sendAction = sendAction;
window.confirmDelete = confirmDelete;
window.openServerFolder = openServerFolder;