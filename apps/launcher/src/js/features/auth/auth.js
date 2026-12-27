import {
    getAccounts, getActiveAccountId, getAuthSession, accountId,
    loginOffline, loginMicrosoftStart, loginMicrosoftPoll, loginMicrosoftLegacy, cancelMicrosoftLogin,
    fetchAccounts, addAccount, removeAccount, setActiveAccount,
} from '../../core/state.js';
import { openExternal, listen } from '../../core/tauri.js';
import { updateStatus } from '../../ui/ui.js';
import { showConfirm } from '../../ui/dialogs.js';
import { icon } from '../../core/icons.js';
import { accountFace } from '../wardrobe.js';

const loginModal = document.getElementById('login-modal');
const loginStatus = document.getElementById('login-status');
const accountLabel = document.getElementById('account-label');
const usernameInput = document.getElementById('login-username-input');
const msLoginBtn = document.getElementById('login-microsoft-btn');
const msCancelBtn = document.getElementById('login-microsoft-cancel-btn');
const msCountdown = document.getElementById('login-ms-countdown');
const accountSublabel = document.getElementById('account-sublabel');
const accountAvatar = document.getElementById('account-avatar');
const accountsModal = document.getElementById('accounts-modal');
const accountsList = document.getElementById('accounts-list');

const MICROSOFT_LOGIN_ENABLED = true;
const USERNAME_REGEX = /^[A-Za-z0-9_]{3,16}$/;

let countdownInterval = null;
let msLoginInProgress = false;
let loginAttempt = 0;
let pendingCancel = null;
let activeGeneration = null;
let volverASelector = false;
let retryAccounts = false;

export function initLoginProgress() {
    void listen('ms-login-progress', ({ payload: [generation, message] }) => {
        if (msLoginInProgress && generation === activeGeneration) {
            setLoginMessage(message);
        }
    }).catch(() => updateStatus('No se pudo mostrar el progreso de Microsoft.'));
}

export async function initAuth() {
    renderAccountUI();
    try {
        await fetchAccounts();
        retryAccounts = false;
    } catch {
        retryAccounts = true;
        updateStatus('No se pudieron leer las cuentas. Pulsá Iniciar sesión para reintentar.');
        return;
    }
    renderAccountUI();
    if (getAuthSession()) {
        updateStatus(`Sesión iniciada como ${getAuthSession().username} (${tipoDeCuenta(getAuthSession())})`);
    }
}

function tipoDeCuenta(session) {
    if (session.temporary) return 'sesión temporal';
    if (session.userType !== 'msa') return 'no premium';
    return session.ownsMinecraft ? 'premium' : 'sin licencia';
}

function capitalizar(texto) {
    return texto.charAt(0).toUpperCase() + texto.slice(1);
}

function avatarDeCuenta(session) {
    if (session.userType !== 'msa') return icon('user');
    return accountFace(accountId(session)) ?? icon(session.ownsMinecraft ? 'crown' : 'triangle-alert');
}

export function renderAccountUI() {
    if (getAuthSession()) {
        if (accountLabel) accountLabel.innerText = getAuthSession().username;
        if (accountSublabel) accountSublabel.innerText = capitalizar(tipoDeCuenta(getAuthSession()));
        if (accountAvatar) accountAvatar.replaceChildren(avatarDeCuenta(getAuthSession()));
    } else {
        if (accountLabel) accountLabel.innerText = 'Iniciar sesión';
        if (accountSublabel) accountSublabel.innerText = '';
        if (accountAvatar) accountAvatar.replaceChildren(icon('user'));
    }
    renderAccountsList();
}

function renderAccountsList() {
    if (!accountsList) return;
    accountsList.replaceChildren();

    if (!getAccounts().length) {
        const vacio = document.createElement('p');
        vacio.className = 'hint-text';
        vacio.innerText = 'Todavía no agregaste ninguna cuenta.';
        accountsList.appendChild(vacio);
        return;
    }

    for (const cuenta of getAccounts()) {
        const id = accountId(cuenta);
        const fila = document.createElement('div');
        fila.className = 'account-item';
        fila.classList.toggle('active', id === getActiveAccountId());

        const seleccionar = document.createElement('button');
        seleccionar.className = 'account-item-main';
        seleccionar.addEventListener('click', () => handleSwitchAccount(id));

        const avatar = document.createElement('span');
        avatar.className = 'account-avatar';
        avatar.replaceChildren(avatarDeCuenta(cuenta));

        const textos = document.createElement('span');
        textos.className = 'account-item-text';
        const nombre = document.createElement('span');
        nombre.className = 'account-item-name';
        nombre.innerText = cuenta.username;
        const tipo = document.createElement('span');
        tipo.className = 'account-item-type';
        tipo.innerText = tipoDeCuenta(cuenta);
        textos.append(nombre, tipo);

        seleccionar.append(avatar, textos);

        if (id === getActiveAccountId()) {
            const marca = document.createElement('span');
            marca.className = 'account-item-check';
            marca.replaceChildren(icon('check'));
            seleccionar.appendChild(marca);
        }

        const quitar = document.createElement('button');
        quitar.className = 'account-item-remove';
        quitar.title = `Cerrar la sesión de ${cuenta.username}`;
        quitar.setAttribute('aria-label', `Cerrar la sesión de ${cuenta.username}`);
        quitar.replaceChildren(icon('x'));
        quitar.addEventListener('click', () => handleRemoveAccount(id, cuenta.username));

        fila.append(seleccionar, quitar);
        accountsList.appendChild(fila);
    }
}

export async function handleAccountButton() {
    if (retryAccounts) await initAuth();
    if (getAccounts().length) {
        openAccountsModal();
    } else {
        openLoginModal();
    }
}

export function openAccountsModal() {
    renderAccountsList();
    accountsModal?.classList.remove('hidden');
}

export function closeAccountsModal() {
    accountsModal?.classList.add('hidden');
}

export function handleAddAccount() {
    volverASelector = true;
    closeAccountsModal();
    openLoginModal();
}

async function handleSwitchAccount(id) {
    if (id === getActiveAccountId()) {
        closeAccountsModal();
        return;
    }
    try {
        updateStatus('Cambiando de cuenta...');
        await setActiveAccount(id);
    } catch (e) {
        updateStatus(`No se pudo cambiar de cuenta: ${e}`);
        return;
    }

    renderAccountUI();

    if (getActiveAccountId() !== id) {
        updateStatus('Esa cuenta venció y se quitó. Agregala de nuevo para usarla.');
        return;
    }

    updateStatus(`Ahora jugás como ${getAuthSession().username} (${tipoDeCuenta(getAuthSession())})`);
    closeAccountsModal();
}

async function handleRemoveAccount(id, username) {
    const confirmado = await showConfirm(
        `Se va a cerrar la sesión de "${username}" y la cuenta se quita del launcher.`,
        '¿Estás seguro?',
    );
    if (!confirmado) return;

    try {
        await removeAccount(id);
    } catch (e) {
        updateStatus(`No se pudo quitar la cuenta: ${e}`);
        return;
    }

    renderAccountUI();
    updateStatus(getAuthSession()
        ? `Sesión cerrada. Ahora jugás como ${getAuthSession().username}.`
        : 'Sesión cerrada. Agregá una cuenta para poder jugar.');
}


export function openLoginModal() {
    setLoginMessage('');
    loginModal?.classList.remove('hidden');
}

export function closeLoginModal() {
    loginAttempt++;
    if (msLoginInProgress) {
        void handleMicrosoftLoginCancel();
    }
    loginModal?.classList.add('hidden');
    if (volverASelector) {
        volverASelector = false;
        openAccountsModal();
    }
}

function setLoginMessage(message, isError = false) {
    if (!loginStatus) return;
    loginStatus.innerText = message;
    loginStatus.style.color = isError ? 'var(--danger)' : '';
}

function startCountdown(expiresIn) {
    stopCountdown();
    const timer = document.getElementById('login-time');
    if (timer) {
        timer.max = expiresIn;
        timer.classList.remove('hidden');
    }
    let remaining = expiresIn;
    updateCountdownText(remaining);
    countdownInterval = setInterval(() => {
        remaining -= 1;
        if (remaining <= 0) {
            stopCountdown();
            return;
        }
        updateCountdownText(remaining);
    }, 1000);
}

function updateCountdownText(remaining) {
    if (!msCountdown) return;
    const timer = document.getElementById('login-time');
    if (timer) timer.value = remaining;
    const mins = Math.floor(remaining / 60);
    const secs = remaining % 60;
    msCountdown.innerText = `Expira en ${mins}:${secs.toString().padStart(2, '0')}`;
}

function stopCountdown() {
    if (countdownInterval) {
        clearInterval(countdownInterval);
        countdownInterval = null;
    }
    document.getElementById('login-time')?.classList.add('hidden');
    if (msCountdown) msCountdown.innerText = '';
}

function setMsLoginUiState(inProgress) {
    msLoginInProgress = inProgress;
    const offline = document.getElementById('login-offline-btn');
    if (offline) offline.disabled = inProgress;
    if (!inProgress) {
        activeGeneration = null;
        document.getElementById('login-device')?.classList.add('hidden');
        const code = document.getElementById('login-code');
        if (code) code.value = '';
        for (const id of ['login-copy', 'login-browser']) {
            const btn = document.getElementById(id);
            if (btn) btn.onclick = null;
        }
    }
    if (msLoginBtn) msLoginBtn.classList.toggle('hidden', inProgress);
    if (msCancelBtn) msCancelBtn.classList.toggle('hidden', !inProgress);
}

export async function handleOfflineLogin(username) {
    if (msLoginInProgress) return;
    const trimmed = (username || '').trim();

    if (!trimmed) {
        setLoginMessage('Ingresá un nombre de usuario para poder jugar.', true);
        usernameInput?.focus();
        return;
    }
    if (!USERNAME_REGEX.test(trimmed)) {
        setLoginMessage('Nombre inválido: usá entre 3 y 16 caracteres (letras, números y "_").', true);
        usernameInput?.focus();
        return;
    }

    try {
        const attempt = ++loginAttempt;
        const session = await loginOffline(trimmed);
        if (attempt !== loginAttempt) return;
        await finishLogin(session);
    } catch (e) {
        setLoginMessage(`Error: ${e}`, true);
    }
}

function showDevice(info, attempt) {
    const allowed = [
        'https://www.microsoft.com/link',
        'https://microsoft.com/link',
        'https://microsoft.com/devicelogin',
        'https://www.microsoft.com/devicelogin',
        'https://login.microsoftonline.com/common/oauth2/deviceauth',
    ];
    const url = info.verificationUri?.replace(/\/$/, '');
    if (!allowed.includes(url) || !info.userCode) throw new Error('Enlace o código de Microsoft no válido.');
    const openBrowser = async () => {
        try {
            await openExternal(url);
        } catch {
            if (attempt === loginAttempt) setLoginMessage('Abrí ' + url + ' e ingresá el código.');
        }
    };
    const copy = document.getElementById('login-copy');
    const browser = document.getElementById('login-browser');
    const code = document.getElementById('login-code');
    if (code && copy && browser) {
        code.value = info.userCode;
        code.onclick = () => code.select();
        copy.textContent = 'Copiar código';
        copy.classList.remove('copied');
        copy.onclick = async () => {
            try {
                await navigator.clipboard.writeText(code.value);
                if (attempt === loginAttempt) {
                    copy.classList.add('copied');
                    copy.textContent = '✓ Copiado';
                }
            } catch {
                code.select();
                setLoginMessage('Copiá el código seleccionado y pegalo en Microsoft.');
            }
        };
        browser.onclick = openBrowser;
        document.getElementById('login-device').classList.remove('hidden');
    }
    setLoginMessage('Ingresá este código en ' + url + '. Al autorizar, la sesión se iniciará automáticamente.');
    void openBrowser();
}

export async function handleMicrosoftLogin() {
    if (!MICROSOFT_LOGIN_ENABLED) {
        setLoginMessage('El inicio de sesión con Microsoft estará disponible próximamente.');
        return;
    }
    if (msLoginInProgress) return;

    const attempt = ++loginAttempt;
    setMsLoginUiState(true);
    setLoginMessage('Conectando con Microsoft…');
    try {
        let session;
        let info;
        try {
            if (pendingCancel) await pendingCancel;
            if (attempt !== loginAttempt) return;
            info = await loginMicrosoftStart();
        } catch (error) {
            if (attempt !== loginAttempt) return;
            if (!String(error).includes('no reconoce el client_id')) throw error;
            setLoginMessage('Continuá en la ventana de Microsoft. Al terminar volverás al launcher.');
            session = await loginMicrosoftLegacy();
        }
        if (attempt !== loginAttempt) return;
        if (info) {
            activeGeneration = info.generation;
            showDevice(info, attempt);
            startCountdown(info.expiresIn);
            session = await loginMicrosoftPoll(info.deviceCode, info.interval, info.expiresIn, info.generation);
        }
        if (attempt !== loginAttempt) return;
        stopCountdown();
        setMsLoginUiState(false);
        await finishLogin(session);
    } catch (error) {
        if (attempt !== loginAttempt) return;
        stopCountdown();
        setMsLoginUiState(false);
        if (msLoginBtn) msLoginBtn.textContent = 'Reintentar con Microsoft';
        setLoginMessage(`Error: ${error}`, true);
    }
}

export async function handleMicrosoftLoginCancel() {
    if (!msLoginInProgress) return;
    const attempt = ++loginAttempt;
    stopCountdown();
    setMsLoginUiState(false);
    setLoginMessage('Inicio de sesión cancelado.');
    const cancellation = pendingCancel ?? cancelMicrosoftLogin();
    pendingCancel = cancellation;
    try {
        await cancellation;
    } catch {
        if (attempt === loginAttempt) setLoginMessage('Se descartó el acceso, pero no se pudo detener la consulta.', true);
    } finally {
        if (pendingCancel === cancellation) pendingCancel = null;
    }
}

async function finishLogin(session) {
    const yaEstaba = getAccounts().some(a => accountId(a) === accountId(session));
    await addAccount(session);

    if (usernameInput) usernameInput.value = '';
    setLoginMessage('');
    volverASelector = false;
    closeLoginModal();

    renderAccountUI();
    if (getAuthSession()?.temporary) {
        updateStatus('Sesión temporal. Desbloqueá el llavero e iniciá sesión de nuevo para guardarla.');
        return;
    }
    updateStatus(yaEstaba
        ? `Sesión renovada como ${session.username} (${tipoDeCuenta(session)})`
        : `Sesión iniciada como ${session.username} (${tipoDeCuenta(session)})`);
}

document.addEventListener('lumineria:renew-login', () => {
    openLoginModal();
    setLoginMessage('Volvé a autorizar la cuenta de Microsoft para jugar.');
});

document.addEventListener('lumineria:require-login', () => {
    handleAccountButton();
});