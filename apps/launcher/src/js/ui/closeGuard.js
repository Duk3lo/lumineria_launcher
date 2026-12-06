// Barra pequeña abajo cuando se intenta cerrar el launcher con Minecraft abierto.
import { createEl } from '../core/domSafety.js';
import { invoke, listen } from '../core/tauri.js';

let bar = null;

function hide() {
    bar?.remove();
    bar = null;
}

function salir(killGames) {
    invoke('exit_app', { killGames }).catch((e) => console.warn('No se pudo salir:', e));
}

function show(count) {
    if (bar) return;
    const texto = count > 1 ? `Hay ${count} juegos abiertos.` : 'Minecraft sigue abierto.';
    const btn = (label, className, onClick) => {
        const b = createEl('button', { className, text: label, attrs: { type: 'button' } });
        b.addEventListener('click', onClick);
        return b;
    };
    bar = createEl('div', { className: 'close-guard', attrs: { role: 'alertdialog', 'aria-label': 'Cerrar el launcher' } }, [
        createEl('span', { className: 'close-guard-text', text: `${texto} ¿Qué hacemos al salir?` }),
        btn('Cerrar juego y salir', 'primary-btn', () => salir(true)),
        btn('Salir y dejarlo abierto', 'secondary-btn', () => salir(false)),
        btn('Cancelar', 'secondary-btn', hide),
    ]);
    document.body.appendChild(bar);
    bar.querySelector('button').focus();
}

export function initCloseGuard() {
    listen('close-blocked', (e) => show(Number(e.payload) || 1));
}
