import { setMotd, setPort, uploadServerIcon } from '../../features/actions.js';
import { showConfirm } from '../confirmModal.js';
import { toastWarning } from '../toast.js';
import { withGuard } from '../guard.js';
import { readFileAsBase64 } from '../../utils/readFile.js';
import { serversStore, current } from '../../core/appState.js';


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

    initIconPicker();
    serversStore.subscribe(() => {
        if (!document.getElementById('server-icon-input')?.files?.length) showIconPreview(null);
    });

    const btnIcon = document.getElementById('btn-upload-icon');
    if (btnIcon) {
        withGuard(btnIcon, async () => {
            const fileInput = document.getElementById('server-icon-input');
            if (!fileInput || fileInput.files.length === 0) return void toastWarning("Selecciona una imagen");
            const file = fileInput.files[0];
            await uploadServerIcon(current.id, await readFileAsBase64(file));
            fileInput.value = "";
            showIconPreview(null);
        }, 'Subiendo...');
    }
}

const ICON_HINT = 'PNG, JPG o WebP · se ajusta a 64x64. También puedes arrastrarla aquí.';
let previewUrl = null;

// Muestra (o limpia, con null) la vista previa del ícono elegido.
function showIconPreview(file) {
    const img = document.getElementById('server-icon-preview');
    const empty = document.getElementById('server-icon-empty');
    const name = document.getElementById('server-icon-name');
    if (previewUrl) URL.revokeObjectURL(previewUrl);
    previewUrl = file ? URL.createObjectURL(file) : null;
    // Sin archivo elegido se muestra el ícono que el servidor tiene ahora.
    const currentIcon = !file && current.icon ? `data:image/png;base64,${current.icon}` : null;
    const shown = previewUrl || currentIcon;
    if (shown) img.src = shown; else img.removeAttribute('src');
    img.hidden = !shown;
    empty.style.display = shown ? 'none' : '';
    name.textContent = file
        ? `${file.name} · ${(file.size / 1024).toFixed(1)} KB`
        : (currentIcon ? `Ícono actual · ${ICON_HINT}` : ICON_HINT);
}

function initIconPicker() {
    const input = document.getElementById('server-icon-input');
    const zone = document.getElementById('icon-dropzone');
    const pick = document.getElementById('btn-pick-icon');
    if (!input || !zone || !pick) return;

    const accept = (file) => {
        if (!file || !/^image\/(png|jpeg|webp)$/.test(file.type)) {
            input.value = '';
            showIconPreview(null);
            return void toastWarning('El ícono debe ser PNG, JPG o WebP');
        }
        showIconPreview(file);
    };

    pick.onclick = () => input.click();
    input.onchange = () => accept(input.files[0]);
    zone.addEventListener('dragover', (e) => { e.preventDefault(); zone.classList.add('is-drop'); });
    zone.addEventListener('dragleave', () => zone.classList.remove('is-drop'));
    zone.addEventListener('drop', (e) => {
        e.preventDefault();
        zone.classList.remove('is-drop');
        const file = e.dataTransfer?.files?.[0];
        if (!file) return;
        const dt = new DataTransfer();
        dt.items.add(file);
        input.files = dt.files;
        accept(file);
    });
}
