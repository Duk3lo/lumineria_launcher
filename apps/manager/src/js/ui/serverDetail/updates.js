import { updateAllServer } from '../../features/actions.js';
import { getLatestLoaderVersion } from '../../features/creator.js';
import { showConfirm } from '../confirmModal.js';
import { toastWarning, toastError } from '../toast.js';
import { withGuard } from '../guard.js';
import { updateStatus } from '../status.js';
import { appendUpdateLog } from './logs.js';
import { STATE } from '../../core/state.js';

const current = STATE.current;

// Busca la última versión del motor. Devuelve `{ loaderVersion }`, o null si
// hay que abortar (ya se avisó al usuario).
async function findLatestLoader() {
    appendUpdateLog(`> Buscando la última compilación de ${current.type} para MC ${current.mcVersion}...`);
    updateStatus("Buscando última versión del motor...", "#f9e2af");
    try {
        const loaderVersion = await getLatestLoaderVersion(current.type, current.mcVersion);
        if (['fabric', 'forge', 'neoforge'].includes(current.type) && !loaderVersion) {
            appendUpdateLog(`❌ No encontré una versión de ${current.type} disponible para MC ${current.mcVersion}.`);
            toastWarning(`No encontré una versión de ${current.type} disponible para MC ${current.mcVersion}.`);
            return null;
        }
        if (loaderVersion) {
            appendUpdateLog(`✔ Última versión encontrada: ${loaderVersion}`);
        }
        return { loaderVersion };
    } catch (e) {
        appendUpdateLog(`❌ Error buscando la última versión del motor: ${e}`);
        toastError(e, "No se pudo buscar la última versión del motor");
        return null;
    }
}

export function initUpdatesTab() {
    const btnUpdateEngine = document.getElementById('btn-update-engine');
    if (btnUpdateEngine) {
        withGuard(btnUpdateEngine, async () => {
            const ok = await showConfirm(
                `Esto va a:\n• Detener el servidor si está corriendo\n• Descargar la última compilación estable del motor (${current.type}) para MC ${current.mcVersion}\n• Borrar binarios viejos y redescargar el jar\n• Reiniciar el servidor si estaba corriendo\n\nNo toca mods ni plugins.\n\n¿Continuar?`,
                'Actualizar Compilado del Motor'
            );
            if (!ok) return;

            const found = await findLatestLoader();
            if (!found) return;

            await updateAllServer(current.id, found.loaderVersion, false, true);
        }, '⏳ Actualizando...');
    }

    const btnRepairEngine = document.getElementById('btn-repair-engine');
    if (btnRepairEngine) {
        withGuard(btnRepairEngine, async () => {
            const ok = await showConfirm(
                `Esto va a:\n• Detener el servidor si está corriendo\n• Borrar el jar y las librerías actuales, aunque ya estén "al día"\n• Volver a descargar/instalar el motor desde cero (${current.type}, MC ${current.mcVersion})\n• Reiniciar el servidor si estaba corriendo\n\nUsalo si sospechás que el jar o las librerías se corrompieron.\n\n¿Continuar?`,
                'Reparar Motor'
            );
            if (!ok) return;

            appendUpdateLog(`> Reparando motor (${current.type} MC ${current.mcVersion}) — reinstalación forzada...`);
            let loaderVersion = null;
            if (['fabric', 'forge', 'neoforge'].includes(current.type)) {
                try {
                    loaderVersion = await getLatestLoaderVersion(current.type, current.mcVersion);
                } catch (e) {
                    appendUpdateLog(`❌ Error buscando la versión del cargador: ${e}`);
                    return void toastError(e, "No se pudo buscar la versión del cargador");
                }
            }

            await updateAllServer(current.id, loaderVersion, false, true, true); // 👈 force=true
        }, '⏳ Reparando...');
    }

    const btnUpdateMods = document.getElementById('btn-update-mods');
    if (btnUpdateMods) {
        withGuard(btnUpdateMods, async () => {
            const ok = await showConfirm(
                `Esto va a:\n• Detener el servidor si está corriendo\n• Buscar versiones más nuevas de todos los mods/plugins del pack\n• Sincronizar los archivos actualizados al servidor\n• Reiniciar el servidor si estaba corriendo\n\nNo toca el jar del motor.\n\n¿Continuar?`,
                'Actualizar Mods/Plugins'
            );
            if (!ok) return;
            await updateAllServer(current.id, null, true, false);
        }, '⏳ Actualizando...');
    }

    const btnUpdateAll = document.getElementById('btn-update-all');
    if (btnUpdateAll) {
        withGuard(btnUpdateAll, async () => {
            const ok = await showConfirm(
                `Esto va a:\n• Actualizar mods/plugins a sus últimas versiones\n• Actualizar el motor (${current.type}) a la última compilación para MC ${current.mcVersion}\n• Borrar binarios viejos y redescargar todo\n\n¿Continuar?`,
                'Actualizar Todo'
            );
            if (!ok) return;

            const found = await findLatestLoader();
            if (!found) return;

            await updateAllServer(current.id, found.loaderVersion, true, true);
        }, '⏳ Actualizando...');
    }

    const btnClearUpdateConsole = document.getElementById('btn-clear-update-console');
    if (btnClearUpdateConsole) {
        btnClearUpdateConsole.onclick = () => {
            const consoleEl = document.getElementById('update-console');
            if (consoleEl) consoleEl.textContent = 'Esperando actualizaciones...';
        };
    }
}
