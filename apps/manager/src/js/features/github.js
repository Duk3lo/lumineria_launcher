// Cuenta de GitHub del manager: inicio de sesión y acceso del agente conectado.
import { invoke, listen } from '../core/tauri.js';
import { STATE } from '../core/state.js';
import { addressOf } from './connection.js';

const DEVICE_URL = 'https://github.com/login/device';
// Agentes a los que se les dio la sesión. A los demás nunca se les envía.
const AGENTS = 'lumineria.github.agentes';
const RENEW_MS = 5 * 60 * 1000;

let supported = false;
let warned = false;

export const openUrl = path => invoke('plugin:shell|open', { path });

/** Inicia sesión. `show` recibe el texto que explica el paso actual. */
export async function connectGithub(show) {
    const off = await listen('studio-login-code', ({ payload }) => {
        const text = 'Escribí este código en la página de GitHub que se abrió: ' + payload;
        show(text);
        openUrl(DEVICE_URL).catch(() => show(text + ' (' + DEVICE_URL + ')'));
    });
    try {
        show('Pidiendo un código a GitHub…');
        await invoke('studio_login');
        warned = false;
    } finally { off(); }
}

const agents = () => JSON.parse(localStorage.getItem(AGENTS) || '[]');

function currentAgent() {
    if (STATE.mode === 'local') return STATE.selectedFolder && 'local:' + STATE.selectedFolder;
    return addressOf(document.getElementById('input-url').value);
}

/** Recuerda si el agente conectado publica con la sesión de GitHub. */
export function setAgentSession(used) {
    const agent = currentAgent();
    if (!agent) return;
    const others = agents().filter(item => item !== agent);
    localStorage.setItem(AGENTS, JSON.stringify(used ? [...others, agent] : others));
}

export function forgetAgentSessions() {
    localStorage.removeItem(AGENTS);
}

export const agentSessionSupported = () => supported;

/** El acceso de GitHub vence a las 8 horas: el agente recibe siempre uno vigente. */
export async function renewAgentSession(warn) {
    if (!supported || !agents().includes(currentAgent())) return;
    try {
        await invoke('github_renew');
        warned = false;
    } catch (e) {
        if (!warned) warn('No se pudo renovar el acceso a GitHub: ' + (e.message || e));
        warned = true;
    }
}

export function initGithubSession(warn) {
    setInterval(() => renewAgentSession(warn), RENEW_MS);
    return list => {
        supported = list.includes('github_login');
        renewAgentSession(warn);
    };
}
