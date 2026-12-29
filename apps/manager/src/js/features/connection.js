import { invoke } from '../core/tauri.js';
import { STATE } from '../core/state.js';
import { EVENTS, on } from '../core/events.js';
import { invoke_ws_action } from './actions.js';
import { switchTab } from '../ui/tabs.js';
import { showConfirm } from '../ui/confirmModal.js';
import { toast, toastError, toastWarning, friendlyError } from '../ui/toast.js';
import { withGuard } from '../ui/guard.js';
import { CONN, setConnection, currentConnection } from '../ui/connectionState.js';
import { h } from '../utils/dom.js';
import { iconText } from '../core/icons.js';

const RECENTS_KEY = 'lumineria.recentConnections';
const MAX_RECENTS = 5;

function el(id) {
    return document.getElementById(id);
}

function isSecureOrLocal(rawUrl) {
    let u;
    try {
        u = new URL(rawUrl.trim());
    } catch {
        return false;
    }
    if (u.protocol === 'wss:') return true;
    return u.hostname === 'localhost' || u.hostname === '127.0.0.1' || u.hostname === '::1';
}

// Dirección sin usuario, contraseña, query ni token: lo único que se recuerda de una conexión remota.
export function addressOf(rawUrl) {
    try {
        const u = new URL(rawUrl.trim());
        return `${u.protocol}//${u.host}${u.pathname}`;
    } catch {
        return null;
    }
}

// ---------- Conexiones recientes (sin tokens) ----------

function isValidRecent(r) {
    return Boolean(r) && ((r.mode === 'local' && typeof r.folder === 'string')
        || (r.mode === 'remote' && typeof r.address === 'string'));
}

function loadRecents() {
    try {
        const raw = JSON.parse(localStorage.getItem(RECENTS_KEY) || '[]');
        return Array.isArray(raw) ? raw.filter(isValidRecent).slice(0, MAX_RECENTS) : [];
    } catch {
        return [];
    }
}

function recentKey(r) {
    return r.mode === 'local' ? `local:${r.folder}` : `remote:${r.address}`;
}

function rememberConnection(entry) {
    const list = [entry, ...loadRecents().filter(r => recentKey(r) !== recentKey(entry))].slice(0, MAX_RECENTS);
    try {
        localStorage.setItem(RECENTS_KEY, JSON.stringify(list));
    } catch {
        // Sin almacenamiento: la lista simplemente no se guarda.
    }
    renderRecents();
}

function lastSegment(path) {
    return path.split(/[\\/]/).filter(Boolean).pop() || path;
}

function useRecent(r) {
    if (r.mode === 'local') {
        switchTab('local');
        STATE.selectedFolder = r.folder;
        el('folder-path').textContent = r.folder;
        el('btn-start-local').disabled = false;
        toast('Carpeta elegida. Pulsa «Entrar sin GitHub» o entra con tu cuenta.', 'info', { duration: 3000 });
        return;
    }
    switchTab('remote');
    promptToken(r.address);
    toast('Pega el token del agente y pulsa Conectar. La lista no guarda tokens.', 'info', { duration: 4000 });
}

// Deja la dirección en el campo, con el cursor donde va el token.
function promptToken(address) {
    const input = el('input-url');
    input.value = `${address}${address.includes('?') ? '&' : '?'}token=`;
    input.focus();
    input.setSelectionRange(input.value.length, input.value.length);
}

function renderRecents() {
    const list = el('conn-recents-list');
    if (!list) return;
    const items = loadRecents();
    if (items.length === 0) {
        list.replaceChildren(h('li', { className: 'recent-empty' }, 'Aún no hay conexiones recientes.'));
        return;
    }
    list.replaceChildren(...items.map(r => {
        const isLocal = r.mode === 'local';
        const text = isLocal ? iconText('folder', lastSegment(r.folder)) : iconText('globe', r.address);
        const btn = h('button', {
            type: 'button', className: 'recent-btn',
            title: isLocal ? r.folder : r.address,
            'aria-label': isLocal ? `Usar la carpeta ${r.folder}` : `Conectar a ${r.address}`,
        }, text);
        btn.onclick = () => useRecent(r);
        return h('li', {}, btn);
    }));
}

// ---------- Conexión ----------

// Conecta con el agente y pinta el estado. `state` distingue conectar de reconectar.
export async function connectAgent(url, state = CONN.CONNECTING) {
    setConnection(state);
    try {
        await invoke('connect_agent', { url });
        setConnection(CONN.CONNECTED);
        if (STATE.mode === 'local' && STATE.selectedFolder) {
            rememberConnection({ mode: 'local', folder: STATE.selectedFolder });
        } else if (STATE.mode === 'remote') {
            const address = addressOf(url);
            if (address) rememberConnection({ mode: 'remote', address });
        }
        invoke_ws_action({ type: "list_servers" });

        el('view-connection').classList.add('hidden');
        el('view-grid').classList.remove('hidden');

        return true;
    } catch (e) {
        setConnection(CONN.ERROR, { detail: friendlyError(e), canRetry: STATE.mode !== null });
        toastError(e, 'No se pudo conectar con el agente');
        return false;
    }
}

let reconnecting = false;

// Vuelve a conectar con el mismo destino: el agente local se relanza; el remoto usa la dirección del campo.
async function reconnect(state = CONN.RECONNECTING) {
    if (reconnecting) return false;
    reconnecting = true;
    try {
        if (STATE.mode === 'local' && STATE.selectedFolder) {
            const url = await invoke('start_local_agent', { rootPath: STATE.selectedFolder });
            return await connectAgent(url, state);
        }
        if (STATE.mode === 'remote') {
            const url = el('input-url').value.trim();
            if (!url) {
                setConnection(CONN.ERROR, { detail: 'Falta la dirección del agente. Escríbela de nuevo.', canRetry: false });
                return false;
            }
            return await connectAgent(url, state);
        }
        setConnection(CONN.IDLE);
        return false;
    } catch (e) {
        setConnection(CONN.ERROR, { detail: friendlyError(e), canRetry: true });
        toastError(e, 'No se pudo reconectar con el agente');
        return false;
    } finally {
        reconnecting = false;
    }
}

export async function restoreLastConnection() {
    try {
        const last = await invoke('load_last_connection');
        if (!last) return;

        if (last.mode === 'local' && last.folder) {
            STATE.mode = 'local';
            switchTab('local');
            STATE.selectedFolder = last.folder;
            el('folder-path').textContent = STATE.selectedFolder;
            el('btn-start-local').disabled = false;
            toast('Reconectando con tu agente local...', 'info', { duration: 2500 });
            STATE.autoOpenLast = await reconnect(CONN.RECONNECTING);
        } else if (last.mode === 'remote' && last.url) {
            STATE.mode = 'remote';
            switchTab('remote');
            if (last.notice === 'paste_token') {
                promptToken(last.url);
                toast('No se pudo leer el token del llavero del sistema. Pégalo otra vez y pulsa Conectar.',
                    'warning', { duration: 12000 });
                return;
            }
            if (last.notice === 'legacy_plaintext') {
                toast('No hay llavero del sistema disponible: el token sigue sin cifrar en la configuración antigua.',
                    'warning', { duration: 12000 });
            }
            el('input-url').value = last.url;
            // No volvemos a preguntar acá: si ya se guardó antes, el usuario ya confirmó.
            STATE.autoOpenLast = await connectAgent(last.url, CONN.RECONNECTING);
        }
    } catch (e) {
        console.warn('No se pudo restaurar la última conexión', e);
    }
}

function selectFolder(folder) {
    STATE.selectedFolder = folder;
    el('folder-path').textContent = folder;
    el('btn-start-local').disabled = false;
}

// Con `force` sustituye la elegida; sin él solo rellena si aún no hay ninguna
// (la última conexión restaurada manda).
async function useDefaultFolder(force = false) {
    try {
        const folder = await invoke('default_server_folder');
        if (force || !STATE.selectedFolder) selectFolder(folder);
    } catch (e) {
        toastError(e, 'No se pudo preparar la carpeta por defecto');
    }
}

/** Arranca el agente de este equipo y se conecta. Devuelve si lo consiguió. */
export async function startLocal() {
    STATE.mode = 'local';
    try {
        const url = await invoke('start_local_agent', { rootPath: STATE.selectedFolder });
        const ok = await connectAgent(url);
        if (ok) await invoke('save_last_connection', { mode: 'local', folder: STATE.selectedFolder, url: null });
        return ok;
    } catch (e) {
        setConnection(CONN.ERROR, { detail: friendlyError(e), canRetry: true });
        toastError(e, 'No se pudo iniciar el agente local');
        return false;
    }
}

export function initConnection() {
    useDefaultFolder();
    el('btn-default-folder').onclick = () => useDefaultFolder(true);

    el('btn-pick-folder').onclick = async () => {
        let picked = null;
        try {
            picked = await invoke('pick_folder');
        } catch (e) {
            toastError(e, 'No se pudo abrir el selector de carpetas');
        }
        if (picked) selectFolder(picked);
    };

    withGuard(el('btn-start-local'), startLocal, 'Conectando...');

    withGuard(el('btn-connect-remote'), async () => {
        const url = el('input-url').value.trim();
        if (!url) {
            toast('Escribe la dirección del agente (ws://... o wss://...).', 'warning');
            return;
        }

        if (!isSecureOrLocal(url)) {
            const proceed = await showConfirm(
                "Esta URL no usa wss:// (cifrado) y no apunta a localhost.\n" +
                "El token y todo el tráfico (archivos, consola, credenciales RCON) viajarían " +
                "sin cifrar por la red.\n\nSolo continúa si estás conectando a través de un túnel SSH.\n\n" +
                "¿Conectar de todas formas?",
                "Conexión sin cifrar"
            );
            if (!proceed) return;
        }

        STATE.mode = 'remote';
        const ok = await connectAgent(url);
        if (!ok) return;
        const remembered = await invoke('save_last_connection', { mode: 'remote', folder: null, url });
        if (!remembered) {
            toast('No hay llavero del sistema disponible: el token no se guardó. Tendrás que pegarlo la próxima vez.',
                'warning', { duration: 12000 });
        }
    }, 'Conectando...');

    el('input-url').addEventListener('keydown', (e) => {
        if (e.key === 'Enter') el('btn-connect-remote').click();
    });

    withGuard(el('btn-reconnect'), () => reconnect(), 'Reconectando...');

    // Si una petición falla porque el agente ya no responde, se reconecta una vez sola.
    on(EVENTS.CONNECTION_LOST, () => {
        if (currentConnection() !== CONN.CONNECTED || reconnecting) return;
        setConnection(CONN.RECONNECTING);
        toastWarning('Se perdió la conexión con el agente. Los cambios sin guardar del editor no se han enviado. Reconectando...');
        reconnect(CONN.RECONNECTING);
    });

    renderRecents();
    el('btn-refresh-list').onclick = () => invoke_ws_action({ type: "list_servers" });
}
