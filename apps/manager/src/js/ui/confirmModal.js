let current = null; // { close(value) }

function openDialog(modalId, focusId, onKey) {
    const modal = document.getElementById(modalId);
    const previous = document.activeElement;
    modal.classList.remove('hidden');
    return new Promise((resolve) => {
        const finish = (value) => {
            if (current && current.modal !== modal) return;
            modal.classList.add('hidden');
            document.removeEventListener('keydown', keyHandler, true);
            current = null;
            if (previous && previous.focus) previous.focus();
            resolve(value);
        };
        const keyHandler = (ev) => {
            if (ev.key === 'Escape') {
                ev.preventDefault();
                ev.stopPropagation();
                finish(onKey.cancelValue);
            } else if (ev.key === 'Enter' && onKey.enter && ev.target.tagName !== 'BUTTON') {
                ev.preventDefault();
                finish(onKey.enter());
            }
        };
        if (current) current.close(current.cancelValue);
        current = { modal, close: finish, cancelValue: onKey.cancelValue };
        document.addEventListener('keydown', keyHandler, true);
        modal._finish = finish;
        document.getElementById(focusId).focus();
    });
}

// Cierra el diálogo abierto (si lo hay) como si se hubiera cancelado. Lo usa la
// pantalla de conexión al caer el agente, para no dejar promesas colgadas.
export function dismissDialog() {
    if (current) current.close(current.cancelValue);
}

export function initConfirmModal() {
    document.getElementById('btn-confirm-yes').onclick = () => document.getElementById('confirm-modal')._finish?.(true);
    document.getElementById('btn-confirm-no').onclick = () => document.getElementById('confirm-modal')._finish?.(false);

    const input = document.getElementById('prompt-input');
    document.getElementById('btn-prompt-ok').onclick = () => document.getElementById('prompt-modal')._finish?.(input.value.trim() || null);
    document.getElementById('btn-prompt-cancel').onclick = () => document.getElementById('prompt-modal')._finish?.(null);

    // Clic en el fondo oscuro = cancelar
    document.getElementById('confirm-modal').addEventListener('mousedown', (e) => {
        if (e.target.id === 'confirm-modal') e.currentTarget._finish?.(false);
    });
    document.getElementById('prompt-modal').addEventListener('mousedown', (e) => {
        if (e.target.id === 'prompt-modal') e.currentTarget._finish?.(null);
    });
}

// opciones: { danger: true -> botón rojo con etiqueta "Sí, eliminar", confirmLabel }
export function showConfirm(message, title = 'Confirmar acción', { danger, confirmLabel } = {}) {
    // Si no se indica, se considera destructivo cuando el título habla de eliminar/borrar.
    const isDanger = danger ?? /eliminar|borrar|quitar|despublicar/i.test(title);
    document.getElementById('confirm-modal-title').textContent = title;
    document.getElementById('confirm-modal-message').textContent = message;
    const yes = document.getElementById('btn-confirm-yes');
    yes.textContent = confirmLabel || (isDanger ? 'Sí, eliminar' : 'Continuar');
    yes.classList.toggle('danger-btn', isDanger);
    yes.classList.toggle('primary-btn', !isDanger);
    // En acciones destructivas el foco inicial va a "Cancelar" para evitar Enter accidental.
    return openDialog('confirm-modal', isDanger ? 'btn-confirm-no' : 'btn-confirm-yes', { cancelValue: false });
}

// Sustituye a prompt(): devuelve el texto (sin espacios sobrantes) o null si se cancela.
export function showPrompt(message, title = 'Escribe un valor', defaultValue = '') {
    document.getElementById('prompt-modal-title').textContent = title;
    document.getElementById('prompt-modal-message').textContent = message;
    const input = document.getElementById('prompt-input');
    input.value = defaultValue;
    const p = openDialog('prompt-modal', 'prompt-input', {
        cancelValue: null,
        enter: () => input.value.trim() || null,
    });
    input.select();
    return p;
}
