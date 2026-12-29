// Entrada con GitHub en la pantalla inicial: cuenta, agente y publicación en un paso.
import { invoke, listen } from '../core/tauri.js';
import { startLocal } from '../features/connection.js';
import { connectGithub } from '../features/github.js';
import { setUpPublishing } from './publishSettings.js';

const el = id => document.getElementById(id);
const show = text => { el('quick-status').textContent = text; };

async function render() {
    const { login } = await invoke('github_account');
    el('quick-start').textContent = login ? 'Entrar como ' + login : 'Conectar con GitHub';
    show(login ? 'Tu cuenta ya está conectada.' : 'Entrá con tu cuenta y el Manager prepara todo lo demás. Tu clave solo se escribe en GitHub.');
    return login;
}

async function enter() {
    el('quick-start').disabled = true;
    try {
        if (!await render()) await connectGithub(show);
        show('Buscando los modpacks de tu organización…');
        const repos = await invoke('github_repositories');
        show('Preparando este equipo…');
        if (await startLocal()) await setUpPublishing(repos);
        await render();
    } catch (e) {
        show(String(e.message || e));
    } finally {
        el('quick-start').disabled = false;
    }
}

/** Instala la versión nueva si la hay: en ese caso el Manager se reinicia y esto no vuelve. */
export async function updateManager(announce) {
    show('Buscando actualizaciones…');
    await listen('manager-update', ({ payload }) => announce(`Actualizando a la versión ${payload}. El Manager se reiniciará solo.`));
    await invoke('update_manager');
}

export function initQuickStart() {
    el('quick-start').disabled = false;
    el('quick-start').onclick = enter;
    render().catch(e => show(String(e.message || e)));
}
