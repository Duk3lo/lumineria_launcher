import { toastError } from './toast.js';
import { applyActionState } from './serverDetail/actionState.js';

// Evita dobles clics en acciones largas: deshabilita el botón, muestra un spinner
// y, si la acción falla, enseña un error comprensible en vez de perderlo en consola.
export function withGuard(btn, fn, loadingLabel = null) {
    if (!btn) return;
    btn.onclick = async () => {
        const originalText = btn.textContent;
        if (btn.disabled) return;
        btn.disabled = true;
        btn.classList.add('is-loading');
        btn.setAttribute('aria-busy', 'true');
        if (loadingLabel) btn.textContent = loadingLabel.replace(/^⏳\s*/, '');
        try {
            await fn();
        } catch (e) {
            toastError(e, 'No se pudo completar la acción');
        } finally {
            btn.disabled = false;
            btn.classList.remove('is-loading');
            btn.removeAttribute('aria-busy');
            if (loadingLabel) btn.textContent = originalText;
            applyActionState();
        }
    };
}
