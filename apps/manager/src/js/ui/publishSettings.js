import { invoke } from '../core/tauri.js';
import { STATE } from '../core/state.js';
import { toastError, toastWarning, toastSuccess } from './toast.js';
import { setPublishConfigRemote, getPublishConfigRemote } from '../features/actions.js';
import { agentSessionSupported, connectGithub, forgetAgentSessions, openUrl, setAgentSession } from '../features/github.js';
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
let useSession = false;          // el próximo Guardar publica con la cuenta conectada
let installUrl = '';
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

// ---------- Cuenta de GitHub ----------

function showAccount({ login = null, repos = null, text }) {
    el('gh-status').textContent = text;
    el('gh-connect').classList.toggle('hidden', !!login);
    el('gh-logout').classList.toggle('hidden', !login);
    for (const id of ['gh-allow', 'gh-check']) el(id).classList.toggle('hidden', !login);
    el('gh-repo-row').classList.toggle('hidden', !repos?.length);
    el('gh-repo').replaceChildren(...(repos || []).map(repo => {
        const option = document.createElement('option');
        option.value = repo.name;
        option.textContent = repo.name + (repo.pages ? ' (ya tiene web)' : '');
        return option;
    }));
    const saved = repos?.find(repo => repo.name === el('ps-github-repo').value.trim());
    if (saved) el('gh-repo').value = saved.name;
}

async function refreshAccount() {
    try {
        const account = await invoke('github_account');
        installUrl = account.install_url;
        const { login } = account;
        if (!login) {
            showAccount({ text: 'Conectate para publicar sin tokens. Tu clave solo se escribe en GitHub.' });
            return;
        }
        showAccount({ login, text: `Conectado como ${login}. Buscando dónde podés publicar…` });
        const repos = await invoke('github_repositories');
        showAccount({
            login, repos,
            text: repos.length
                ? `Conectado como ${login}. Elegí dónde publicar.`
                : `Conectado como ${login}, pero todavía no podés publicar en ningún repositorio. Si administrás la organización, pulsá «Dar permiso a mi organización». Si no, pedile a quien la administra que lo haga y que te dé permiso de escritura en el repositorio.`,
        });
    } catch (e) {
        el('gh-status').textContent = String(e.message || e);
    }
}

function initAccount() {
    el('gh-connect').onclick = async () => {
        el('gh-connect').disabled = true;
        try {
            await connectGithub(text => { el('gh-status').textContent = text; });
            await refreshAccount();
        } catch (e) {
            el('gh-status').textContent = String(e.message || e);
        } finally {
            el('gh-connect').disabled = false;
        }
    };
    el('gh-allow').onclick = () => openUrl(installUrl).then(() => {
        el('gh-status').textContent = 'Elegí tu organización y el repositorio en GitHub. Al terminar, pulsá «Volver a comprobar».';
    }).catch(() => { el('gh-status').textContent = 'Abrí esta página: ' + installUrl; });
    el('gh-check').onclick = refreshAccount;
    el('gh-logout').onclick = async () => {
        await invoke('github_logout');
        forgetAgentSessions();
        refreshAccount();
    };
    el('gh-use').onclick = async () => {
        if (!agentSessionSupported()) {
            toastWarning('Actualizá el agente para publicar con tu cuenta de GitHub.');
            return;
        }
        el('gh-use').disabled = true;
        try { await publishWithAccount(el('gh-repo').value); }
        finally { el('gh-use').disabled = false; }
    };
}

/** Publica en `repo` con la cuenta conectada. */
async function publishWithAccount(repo) {
    el('ps-github-repo').value = repo;
    autoFillDomain(repo);
    selectDestination('github');
    resetTokenInput();
    useSession = true;
    try { await el('btn-ps-save').onclick(); }
    finally { useSession = false; }
}

/** Repositorio que se puede elegir sin preguntar: el ya configurado o el único con web. */
export function onlyChoice(repos, config) {
    if (config.ssh_host) return null;
    const options = repos.filter(repo => config.github_repo ? repo.name === config.github_repo : repo.pages);
    return options.length === 1 ? options[0].name : null;
}

/** Deja listo el agente local recién conectado. Si hay que decidir algo, abre Publicación. */
export async function setUpPublishing(repos) {
    const repo = onlyChoice(repos, await loadSavedConfig());
    if (repo) await publishWithAccount(repo);
    else openPublishView();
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
        // El agente local informa de si ya tiene un token guardado.
        getPublishConfigRemote().catch(() => { /* sin conexión: no se muestra el estado */ });
        return cfg;
    } catch (e) {
        toastError(e, 'No se pudo leer la configuración de publicación');
        return {};
    }
}

// Muestra la vista "Publicación" en el área de contenido y marca su entrada de la barra lateral.
function openPublishView() {
    document.querySelectorAll('.game-list li').forEach(li => li.classList.remove('active'));
    el('btn-publish-settings').classList.add('active');
    MAIN_VIEWS.forEach(id => el(id)?.classList.add('hidden'));
    el('view-publish-settings').classList.remove('hidden');
    loadSavedConfig().then(refreshAccount);
}

export function initPublishSettings() {
    const repoInput = el('ps-github-repo');
    const tokenInput = el('ps-github-token');

    el('btn-publish-settings').onclick = openPublishView;
    initAccount();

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
                await setPublishConfigRemote(sshHost, remoteBase, domain, githubRepo, githubToken, useSession);
                if (githubToken === TOKEN_CLEAR_MARK) tokenSaved = false;
                else if (githubToken || useSession) tokenSaved = true;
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
                    await setPublishConfigRemote(sshHost, remoteBase, domain, githubRepo, githubToken, useSession);
                    if (githubToken === TOKEN_CLEAR_MARK) tokenSaved = false;
                    else if (githubToken || useSession) tokenSaved = true;
                    resetTokenInput();
                }
            }
            if (useSession || githubToken) setAgentSession(useSession);
            toastSuccess('Configuración de publicación guardada');
        } catch (e) {
            toastError(e, "No se pudo guardar la configuración");
        }
    };
}
