// Marca del estudio en la pantalla principal y cambio de estudio por código.
import { invoke } from '../../core/tauri.js';
import { getBaseDirectory } from '../../core/state.js';
import { applyBrand } from './brand.js';

const $ = (id) => document.getElementById(id);

async function onSubmit(event) {
    event.preventDefault();
    const code = event.submitter?.value === 'default' ? '' : $('studio-code').value.trim();
    if (event.submitter?.value !== 'default' && !code) return;
    $('studio-error').textContent = 'Buscando…';
    try {
        await invoke('set_studio', { baseDir: await getBaseDirectory(), code });
        localStorage.removeItem('lumineria.featuredPack');
        location.reload();
    } catch (e) {
        $('studio-error').textContent = String(e);
    }
}

export async function initStudio() {
    $('btn-studio').addEventListener('click', () => {
        $('studio-error').textContent = '';
        $('studio-dialog').showModal();
    });
    $('studio-cancel').addEventListener('click', () => $('studio-dialog').close());
    $('studio-form').addEventListener('submit', onSubmit);
    try {
        const studio = await invoke('fetch_studio', { baseDir: await getBaseDirectory() });
        if (studio) applyBrand(document, studio);
    } catch (e) {
        console.warn('Marca del estudio no disponible:', e);
    }
}
