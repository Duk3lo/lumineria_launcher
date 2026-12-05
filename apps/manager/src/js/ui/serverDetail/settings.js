import { setMotd, setPort, uploadServerIcon } from '../../features/actions.js';
import { showConfirm } from '../confirmModal.js';
import { toastWarning } from '../toast.js';
import { withGuard } from '../guard.js';
import { readFileAsBase64 } from '../../utils/readFile.js';
import { STATE } from '../../core/state.js';

const current = STATE.current;

export function initSettingsTab() {
    const btnMotd = document.getElementById('btn-set-motd');
    if (btnMotd) {
        withGuard(btnMotd, async () => {
            const input = document.getElementById('motd-input');
            const motd = input.value.trim();
            if (!motd) return void toastWarning("Escribe un MOTD.");
            await setMotd(current.id, motd);
        });
    }

    const btnPort = document.getElementById('btn-set-port');
    if (btnPort) {
        withGuard(btnPort, async () => {
            const input = document.getElementById('port-input');
            const port = parseInt(input.value, 10);
            if (!port || port < 1 || port > 65535) return void toastWarning("Puerto inválido (1-65535).");
            const ok = await showConfirm(
                `Vas a cambiar el puerto a ${port}.\nSe aplica recién la próxima vez que el servidor arranque o se reinicie.\n\n¿Continuar?`,
                'Cambiar Puerto'
            );
            if (!ok) return;
            await setPort(current.id, port);
        });
    }

    const btnIcon = document.getElementById('btn-upload-icon');
    if (btnIcon) {
        withGuard(btnIcon, async () => {
            const fileInput = document.getElementById('server-icon-input');
            if (!fileInput || fileInput.files.length === 0) return void toastWarning("Selecciona una imagen");
            const file = fileInput.files[0];
            await uploadServerIcon(current.id, await readFileAsBase64(file));
            fileInput.value = "";
        }, '⏳ Subiendo...');
    }
}
