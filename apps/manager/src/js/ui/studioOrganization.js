// "Mi estudio": lanza la compilación de los mods de la organización en GitHub Actions.
import { invoke } from '../core/tauri.js';
import { showConfirm } from './confirmModal.js';

export function initOrganization() {
    const field = id => document.getElementById('st-' + id);
    const org = field('org'), repo = field('repo'), status = field('org-status'), build = field('build');
    const saved = 'lumineria.studio.organization';
    const stored = () => (localStorage.getItem(saved) || '').split(',').filter(Boolean);
    // Los repositorios sueltos (`cuenta/repositorio`) solo se usan en los modpacks.
    const history = () => stored().filter(name => !name.includes('/'));
    const showHistory = () => field('organizations').replaceChildren(...history().map(name => new Option(name, name)));
    let generation = 0, building = false;
    showHistory();
    org.value = history()[0] || '';
    function update() { build.disabled = building || !repo.value; }
    function reset() {
        generation++;
        repo.replaceChildren();
        update();
    }
    org.oninput = () => { reset(); status.textContent = ''; };
    repo.onchange = update;
    field('org-load').onclick = async () => {
        reset();
        const run = generation;
        const name = org.value.trim();
        status.textContent = 'Consultando repositorios…';
        try {
            const list = await invoke('studio_repositories', { org: name });
            if (run !== generation) return;
            localStorage.setItem(saved, [name, ...stored().filter(n => n.toLowerCase() !== name.toLowerCase())].join(','));
            showHistory();
            repo.replaceChildren(new Option('Elegí un repositorio', ''),
                ...list.map(r => new Option(r.name + (r.private ? ' · privado' : ' · público'), r.name)));
            status.textContent = list.length + ' repositorios disponibles.';
        } catch (e) { if (run === generation) status.textContent = String(e); }
    };
    build.onclick = async () => {
        if (building || !repo.value) return;
        const organization = org.value.trim(), repository = repo.value, etiqueta = field('tag').value.trim();
        building = true;
        update();
        try {
            if (!await showConfirm('Se ejecutará la matriz STUDIO_BUILD_MATRIX en ' + organization + '/' + repository + ' usando GitHub Actions.', 'Compilar mods del estudio')) return;
            await invoke('studio_build', { org: organization, repo: repository, etiqueta });
            status.textContent = 'Compilación solicitada. Consultá Actions en ' + organization + '/' + repository + '.';
        } catch (e) { status.textContent = String(e); }
        finally { building = false; update(); }
    };
}
