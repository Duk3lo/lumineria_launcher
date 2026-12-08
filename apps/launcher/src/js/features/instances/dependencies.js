import { invoke } from '../../core/tauri.js';
import { showAlert } from '../../ui/dialogs.js';

/**
 * Instala las dependencias que pidan los jars de una instancia propia y cuenta qué
 * se instaló y qué falta. Nunca falla: un problema aquí no impide jugar.
 */
export async function revisarDependencias({ profileId, instanceDir, mcVersion, loaderName }) {
    let report;
    try {
        report = await invoke('ensure_mod_dependencies', { profileId, instanceDir, mcVersion, loaderName });
    } catch (e) {
        console.warn('No se pudieron revisar las dependencias:', e);
        report = { installed: [], missing: [`No se pudieron revisar las dependencias: ${e}`] };
    }

    const lines = [];
    if (report.installed.length) lines.push('Dependencias instaladas:', ...report.installed.map(x => `• ${x}`));
    if (report.missing.length) lines.push('Falta (añádelo a mano si el juego no arranca):', ...report.missing.map(x => `• ${x}`));
    if (!lines.length) return;

    // Sin esperar al diálogo: el aviso no debe retener el lanzamiento.
    showAlert(lines.join('\n'), 'Dependencias de mods');
    if (report.installed.length) {
        document.dispatchEvent(new CustomEvent('lumineria:mods-updated', { detail: { id: profileId } }));
    }
}
