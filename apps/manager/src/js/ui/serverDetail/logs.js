import { appendLine } from '../../features/logs.js';
import { sendConsoleCommand } from '../../features/actions.js';
import { createLogBuffer } from '../../utils/logBuffer.js';
import { STATE } from '../../core/state.js';

const current = STATE.current;

const bufferedPackwizLog = createLogBuffer(() => document.getElementById('packwiz-console'));
const bufferedUpdateLog = createLogBuffer(() => document.getElementById('update-console'));

export function initLogsTab() {
    const btnConsoleSend = document.getElementById('btn-console-send');
    const consoleInput = document.getElementById('console-cmd-input');
    if (btnConsoleSend && consoleInput) {
        const send = () => {
            const cmd = consoleInput.value.trim();
            if (!cmd) return;
            appendLine(`> ${cmd}`);
            sendConsoleCommand(current.id, cmd);
            consoleInput.value = '';
        };
        btnConsoleSend.onclick = send;
        consoleInput.addEventListener('keydown', (e) => {
            if (e.key === 'Enter') send();
        });
    }
}

export function appendPackwizLog(text) {
    if (bufferedPackwizLog._first !== false) {
        const el = document.getElementById('packwiz-console');
        if (el && el.textContent === 'Esperando comandos...') el.textContent = '';
    }
    bufferedPackwizLog(text);
}

// Consola dedicada de la pestaña "Actualizaciones"
export function appendUpdateLog(text) {
    const el = document.getElementById('update-console');
    if (el && el.textContent === 'Esperando actualizaciones...') el.textContent = '';
    bufferedUpdateLog(text);
}
