// Marca del estudio en la pantalla principal y cambio de estudio por código.
import { invoke } from '../../core/tauri.js';
import { getBaseDirectory } from '../../core/state.js';
import { applyBrand } from './brand.js';

const $ = (id) => document.getElementById(id);
const TEXTS = ['studio-name', 'studio-tagline', 'mods-published-note'];

let general = null;   // marca del estudio
let own = null;       // marca del pack destacado, que tiene prioridad
let painted = '';
let original = null;  // textos del launcher sin marca

function paint() {
    const brand = own || general;
    const next = JSON.stringify(brand);
    if (next === painted || (!brand && !original)) return;
    painted = next;
    const logo = document.querySelector('.app-header .logo');
    original ||= { title: document.title, logo: logo.textContent, texts: TEXTS.map((id) => $(id).textContent) };
    applyBrand(document, brand || { name: original.title });
    if (brand) return;
    logo.textContent = original.logo;
    TEXTS.forEach((id, i) => { $(id).textContent = original.texts[i]; });
}

/** Marca propia del pack destacado; sin ella se ve la del estudio. */
export function setPackBrand(studio) {
    own = studio || null;
    paint();
}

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
        general = await invoke('fetch_studio', { baseDir: await getBaseDirectory() });
        paint();
    } catch (e) {
        console.warn('Marca del estudio no disponible:', e);
    }
}
