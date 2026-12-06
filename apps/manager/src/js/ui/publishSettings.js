import { invoke } from '../core/tauri.js';
import { STATE } from '../core/state.js';
import { toastError, toastWarning, toastSuccess } from './toast.js';
import { setPublishConfigRemote, getPublishConfigRemote } from '../features/actions.js';
import { renderPublishDestination } from './serverDetail/publish.js';

const GITHUB_REPO_RE = /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/;
const GITHUB_PAGES_URL_RE = /^https:\/\/[A-Za-z0-9-]+\.github\.io\/[A-Za-z0-9_.-]+$/i;
// Valor especial de githubToken: borra el token guardado en el agente remoto.
const TOKEN_CLEAR_MARK = '-';
// Vistas principales que comparten el área de contenido; la de publicación se oculta al abrir cualquiera.
const MAIN_VIEWS = ['view-connection', 'view-grid', 'view-server-detail', 'view-trash'];
// Opciones del selector de destino. Cada una tiene un botón #ps-dest-<clave>.
const DESTINATIONS = {
    github: 'Publica la web en GitHub Pages. No necesita VPS ni abrir puertos.',
    ssh: 'El agente sube los modpacks por SSH a tu VPS. Necesita acceso SSH con clave.',
    local: 'El agente publica en la carpeta web de este equipo. Sin GitHub ni VPS.',
};

let pendingFill = false;
let tokenSaved = false;          // el agente tiene un token guardado (data.github_token_set)
let tokenClearRequested = false; // el usuario pidió olvidar el token para el próximo Guardar
let destination = 'local';       // 'github' | 'ssh' | 'local'

function el(id) {
    return document.getElementById(id);
}

function githubUrlFor(repo) {
    const [user, name] = repo.split('/');
    return `https://${user.toLowerCase()}.github.io/${name}`;
}

// Si la URL pública está vacía o ya es una URL de GitHub Pages, la rellena con la del repo.
function autoFillDomain(repo) {
    if (!GITHUB_REPO_RE.test(repo)) return;
    const domainEl = el('ps-domain');
    const current = domainEl.value.trim();
    if (current === '' || GITHUB_PAGES_URL_RE.test(current) || /^http:\/\/localhost\b/.test(current)) {
        domainEl.value = githubUrlFor(repo);
    }
}

// El destino guardado manda: con repo de GitHub → GitHub; con host SSH → VPS; si no, local.
function destinationOf(cfg) {
    if (cfg.github_repo) return 'github';
    if (cfg.ssh_host) return 'ssh';
    return 'local';
}

// Muestra el destino elegido: marca el botón, sus campos y la explicación.
function renderDestination() {
    for (const key of Object.keys(DESTINATIONS)) {
        el(`ps-dest-${key}`).setAttribute('aria-checked', String(key === destination));
    }
    el('ps-github').classList.toggle('hidden', destination !== 'github');
    el('ps-ssh').classList.toggle('hidden', destination !== 'ssh');
    el('ps-destination-hint').textContent = DESTINATIONS[destination];
}

function selectDestination(key) {
    destination = key;
    renderDestination();
}

function renderTokenState() {
    const status = el('ps-github-token-status');
    const btnClear = el('btn-ps-github-token-clear');
    if (tokenClearRequested) {
        status.textContent = 'Se borrará al guardar';
    } else if (tokenSaved) {
        status.textContent = 'Token guardado en el agente';
    } else {
        status.textContent = 'No hay token guardado';
    }
    btnClear.classList.toggle('hidden', !tokenSaved || tokenClearRequested);
}

function resetTokenInput() {
    el('ps-github-token').value = '';
    tokenClearRequested = false;
    renderTokenState();
}

function applyGithubState(repo, tokenIsSet) {
    el('ps-github-repo').value = repo || '';
    el('ps-github-repo-field').classList.remove('invalid');
    tokenSaved = !!tokenIsSet;
    resetTokenInput();
}

// Se llama desde main.js cuando llega el evento "publish_config" del agente remoto
export function applyRemotePublishConfig(cfg) {
    renderPublishDestination(cfg);
    // En local manda el repo guardado en el manager; del agente solo interesa si hay token.
    if (STATE.mode === 'remote') applyGithubState(cfg.github_repo, cfg.github_token_set);
    else {
        tokenSaved = !!cfg.github_token_set;
        resetTokenInput();
    }
    if (!pendingFill) return;
    pendingFill = false;
    el('ps-ssh-host').value = cfg.ssh_host || '';
    el('ps-remote-base').value = cfg.remote_base || '~/lumineria';
    el('ps-domain').value = cfg.domain || '';
    selectDestination(destinationOf(cfg));
}

// Carga la configuración guardada en los campos (la usan abrir la vista y "Descartar cambios").
async function loadSavedConfig() {
    el('ps-local-web-card').classList.toggle('hidden', STATE.mode === 'remote');
    resetTokenInput();
    if (STATE.mode === 'remote') {
        pendingFill = true;
        try {
            await getPublishConfigRemote();
        } catch (e) {
            pendingFill = false;
            toastError(e, "No se pudo leer la configuración del agente remoto");
        }
        return;
    }
    try {
        const cfg = await invoke('load_publish_config');
        el('ps-ssh-host').value = cfg.ssh_host || '';
        el('ps-remote-base').value = cfg.remote_base || '~/lumineria';
        el('ps-domain').value = cfg.domain || 'http://localhost';
        el('ps-public-bind').value = cfg.public_bind || '';
        el('ps-acme-domain').value = cfg.acme_domain || '';
        el('ps-acme-email').value = cfg.acme_email || '';
        applyGithubState(cfg.github_repo, false);
        selectDestination(destinationOf(cfg));
    } catch (e) { /* si falla, quedan los placeholders vacíos */ }
    // El agente local informa de si ya tiene un token guardado.
    getPublishConfigRemote().catch(() => { /* sin conexión: no se muestra el estado */ });
}

// Muestra la vista "Publicación" en el área de contenido y marca su entrada de la barra lateral.
function openPublishView() {
    document.querySelectorAll('.game-list li').forEach(li => li.classList.remove('active'));
    el('btn-publish-settings').classList.add('active');
    MAIN_VIEWS.forEach(id => el(id)?.classList.add('hidden'));
    el('view-publish-settings').classList.remove('hidden');
    loadSavedConfig();
}

export function initPublishSettings() {
    const repoInput = el('ps-github-repo');
    const tokenInput = el('ps-github-token');

    el('btn-publish-settings').onclick = openPublishView;

    for (const key of Object.keys(DESTINATIONS)) {
        el(`ps-dest-${key}`).onclick = () => selectDestination(key);
    }

    repoInput.addEventListener('input', () => {
        el('ps-github-repo-field').classList.remove('invalid');
        autoFillDomain(repoInput.value.trim());
    });

    tokenInput.addEventListener('input', () => {
        // Escribir un token nuevo anula la petición de borrado.
        if (tokenInput.value.trim()) tokenClearRequested = false;
        renderTokenState();
    });

    el('btn-ps-github-token-clear').onclick = () => {
        tokenInput.value = '';
        tokenClearRequested = true;
        renderTokenState();
    };

    el('btn-ps-cancel').onclick = () => loadSavedConfig();

    el('btn-ps-save').onclick = async () => {
        const sshHostRaw = el('ps-ssh-host').value.trim();
        const remoteBase = el('ps-remote-base').value.trim() || '~/lumineria';
        const domainRaw = el('ps-domain').value.trim();
        const domain = domainRaw.length > 0 ? domainRaw : 'http://localhost';

        // Solo se guarda el destino elegido: GitHub y SSH no pueden ir a la vez.
        const githubRepoRaw = repoInput.value.trim();
        if (destination === 'github') {
            if (githubRepoRaw && !GITHUB_REPO_RE.test(githubRepoRaw)) {
                el('ps-github-repo-field').classList.add('invalid');
                toastWarning('El repositorio de GitHub debe tener el formato usuario/repositorio');
                return;
            }
            if (!githubRepoRaw) {
                el('ps-github-repo-field').classList.add('invalid');
                toastWarning('Indica el repositorio de GitHub o elige otro destino');
                return;
            }
        }
        if (destination === 'ssh' && !sshHostRaw) {
            toastWarning('Indica el host SSH (usuario@ip-del-vps) o elige otro destino');
            return;
        }
        const githubRepo = destination === 'github' ? githubRepoRaw : null;
        const sshHost = destination === 'ssh' ? sshHostRaw : null;

        const typedToken = tokenInput.value.trim();
        let githubToken = null;
        if (typedToken) githubToken = typedToken;
        else if (tokenClearRequested) githubToken = TOKEN_CLEAR_MARK;

        try {
            if (STATE.mode === 'remote') {
                await setPublishConfigRemote(sshHost, remoteBase, domain, githubRepo, githubToken);
                if (githubToken === TOKEN_CLEAR_MARK) tokenSaved = false;
                else if (githubToken) tokenSaved = true;
                resetTokenInput();
            } else {
                const publicBind = el('ps-public-bind').value.trim() || null;
                const acmeDomain = el('ps-acme-domain').value.trim() || null;
                const acmeEmail = el('ps-acme-email').value.trim() || null;
                await invoke('save_publish_config', {
                    sshHost, remoteBase, domain, publicBind, acmeDomain, acmeEmail, githubRepo,
                });
                // Aplicarlo ya al agente local (token incluido) sin esperar a reiniciarlo.
                if (githubRepo || githubToken) {
                    await setPublishConfigRemote(sshHost, remoteBase, domain, githubRepo, githubToken);
                    if (githubToken === TOKEN_CLEAR_MARK) tokenSaved = false;
                    else if (githubToken) tokenSaved = true;
                    resetTokenInput();
                }
            }
            toastSuccess('Configuración de publicación guardada');
        } catch (e) {
            toastError(e, "No se pudo guardar la configuración");
        }
    };
}
