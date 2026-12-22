import { invoke } from '../../core/tauri.js';
import { getInstanceState } from '../../core/instanceState.js';
import { showConfirm } from '../../ui/dialogs.js';

export function configureMaintenance(id, profile, refresh) {
    const open = document.getElementById('btn-maintain');
    const managed = !profile || profile.is_local || profile.is_official || profile.packwiz_url;
    open.classList.toggle('hidden', !!managed);
    if (managed) return;
    const modal = document.getElementById('maintenance-modal');
    const status = document.getElementById('maintenance-status');
    const close = document.getElementById('maintenance-close');
    const buttons = [...modal.querySelectorAll('[data-maintain]')];
    open.onclick = () => {
        status.textContent = '';
        document.getElementById('maintenance-profile').textContent =
            [profile.title, profile.mc_version, profile.loader_name, profile.loader_version].filter(Boolean).join(' · ');
        modal.classList.remove('hidden');
        buttons[0].focus();
    };
    close.onclick = () => modal.classList.add('hidden');
    for (const button of buttons) {
        const mode = button.dataset.maintain;
        button.classList.toggle('hidden', mode === 'remote' && !profile.modrinth_project_id);
        button.onclick = async () => {
            if (getInstanceState(id).phase !== 'idle') {
                status.textContent = 'Cerrá el juego y esperá a que terminen las descargas.';
                return;
            }
            for (const control of [...buttons, close]) control.disabled = true;
            status.textContent = 'Preparando la vista previa. Los archivos actuales se conservan.';
            try {
                const invitation = mode === 'invite' ? document.getElementById('maintenance-code').value.trim() : null;
                const summary = await invoke('maintain_pack', { id, mode: invitation !== null ? 'local' : mode, invitation });
                const accept = await showConfirm(summary, '¿Aplicar estos cambios?');
                const total = await invoke('finish_pack', { id, accept });
                status.textContent = accept ? `Operación completada. Archivos modificados: ${total}.` : 'Operación cancelada.';
                if (accept) refresh();
            } catch (error) {
                status.textContent = error.kind === 'cancelled' ? 'Operación cancelada.' : String(error);
            } finally {
                for (const control of [...buttons, close]) control.disabled = false;
            }
        };
    }
}
