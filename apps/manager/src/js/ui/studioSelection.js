// Mods del estudio en la página de cada modpack: busca los JAR en las releases de
// GitHub, permite incluirlos o quitarlos y, si se activa, los mantiene al día.
import { invoke, listen } from '../core/tauri.js';
import { EVENTS, on } from '../core/events.js';
import { busyStore, currentServerStore, serversStore } from '../core/appState.js';
import { addMod, deleteFile, listPackwizMods } from '../features/actions.js';
import { showConfirm } from './confirmModal.js';
import { h } from '../utils/dom.js';

const DEVICE_URL = 'https://github.com/login/device';
const STUDIOS = 'lumineria.studio.organization';
const CACHE_MS = 5 * 60 * 1000;
const AUTO_MS = 5 * 60 * 1000;
const CONFIRM_MS = 90 * 1000;

const digest = asset => /^sha256:[a-f0-9]{64}$/i.test(asset.digest) ? asset.digest.slice(7).toLowerCase() : null;
const assetKey = asset => digest(asset) || asset.url;
const hashKey = asset => 'lumineria.studio.hash.' + assetKey(asset);
const source = asset => asset.organization + '/' + asset.repo;
/** Nombre del mod sin versión: `damatapada-1.0.0.jar` → `damatapada`. */
const family = asset => asset.organization + '/' + asset.name.replace(/\.jar$/i, '').split(/[-_+]v?(?=\d)/i)[0].toLowerCase();
/** Nombre sin cargador ni versiones: las variantes de un mod comparten raíz. */
const stem = asset => asset.organization + '/' + asset.name.toLowerCase().replace(/\.jar$/, '')
    .split(/[-_+]/).filter(part => !/^(fabric|neoforge|forge|quilt|(mc|v)?\d[\d.x]*)$/.test(part)).join('-');
const familyKey = name => 'familia:' + name;
const inMods = mod => /^mods\/[^/]+\.pw\.toml$/i.test(mod.toml_path);
/** Un mod sin su JAR no cuenta como instalado. */
const isMod = mod => inMods(mod) && !mod.missing_file;
const load = (key, separator) => (localStorage.getItem(key) || '').split(separator).filter(Boolean);

/** JAR jugables, uno por contenido. Si hay copia pública y privada, queda la pública. */
export function releaseChoices(assets) {
    const result = new Map();
    for (const asset of assets) {
        if (!/\.jar$/i.test(asset.name) || /-(sources|javadoc|dev)\.jar$/i.test(asset.name)) continue;
        const key = assetKey(asset);
        if (!result.has(key) || (result.get(key).private && !asset.private)) result.set(key, asset);
    }
    return [...result.values()];
}

export function installedAsset(asset, mods) {
    const sha = digest(asset);
    const known = [sha, ...(localStorage.getItem(hashKey(asset))?.split(',') || [])].filter(Boolean);
    // La misma URL con otro sha256 es un JAR que se volvió a subir: no es el instalado.
    const replaced = mod => sha && mod.hash?.length === 64 && mod.hash.toLowerCase() !== sha;
    return mods.find(mod => isMod(mod) &&
        (known.includes(mod.hash?.toLowerCase()) || (mod.github_release === asset.url && !replaced(mod))));
}

/**
 * Qué mostrar marcado por cada JAR. Se propone la última entrega de cada mod si no se
 * descartó. Un mod nuevo solo se propone si su release trae un único JAR: con varios
 * (Fabric, NeoForge…) hace falta que `supported` confirme cuál sirve para el pack.
 * `replaces` es el metaarchivo de la versión anterior.
 */
export function planSelection(assets, mods, discarded, supported = () => undefined) {
    const choices = releaseChoices(assets);
    const copies = Map.groupBy(assets, assetKey);
    // Publicar una copia de un JAR viejo no lo convierte en el más nuevo.
    const date = asset => copies.get(assetKey(asset)).map(copy => copy.updated || '').sort()[0];
    const perRelease = Map.groupBy(choices, asset => source(asset) + '@' + asset.tag);
    const releases = asset => copies.get(assetKey(asset)).map(copy => source(copy) + '@' + copy.tag);
    const groups = [...Map.groupBy(choices, family).values()];
    const current = group => mods.find(mod => inMods(mod) &&
        group.some(asset => installedAsset(asset, [mod]) || mod.filename === 'mods/' + asset.name));
    const lastOf = sorted => {
        const newest = releases(sorted[0]);
        return sorted.filter(asset => releases(asset).some(release => newest.includes(release)) && supported(asset) !== false);
    };
    const byDate = group => group.toSorted((a, b) => date(b).localeCompare(date(a)));
    // Una variante de un mod que ya está, u otra igual de válida, no se propone sola.
    const roots = Map.groupBy(groups.filter(group => current(group) || lastOf(byDate(group)).length), group => stem(group[0]));
    return groups.flatMap(group => {
        const sorted = byDate(group);
        const latest = lastOf(sorted);
        const installed = new Map(sorted.map(asset => [asset, installedAsset(asset, mods)]));
        const exact = [...installed.values()].find(Boolean);
        const old = exact || mods.find(mod => inMods(mod) && group.some(asset => mod.filename === 'mods/' + asset.name));
        const single = latest.length === 1 && (old || (!discarded.has(familyKey(family(latest[0]))) && (supported(latest[0])
            ? roots.get(stem(latest[0])).length === 1
            : perRelease.get(source(latest[0]) + '@' + latest[0].tag).length === 1)));
        const proposed = single && !installed.get(latest[0]) && !discarded.has(assetKey(latest[0])) ? latest[0] : null;
        return sorted.map(asset => ({
            asset,
            family: family(asset),
            installed: installed.get(asset),
            wanted: proposed ? asset === proposed : Boolean(installed.get(asset)),
            repair: mods.some(mod => inMods(mod) && mod.missing_file && mod.hash && mod.hash.toLowerCase() === digest(asset)),
            replaces: asset === proposed && old ? old.toml_path : null,
            // La copia pública de la que descargaba ya no está: hay que servir la privada.
            moved: Boolean(asset.private && installed.get(asset)?.github_release && installed.get(asset).github_release !== asset.url &&
                !assets.some(other => other.url === installed.get(asset).github_release)),
            // Solo se incluye sin preguntar lo comprobado para este pack.
            include: asset === proposed && !old && supported(asset) === true,
            latest: latest.includes(asset) && !old,
        }));
    });
}

function inventory(id) {
    return new Promise((resolve, reject) => {
        const finish = callback => value => { clearTimeout(timer); off(); callback(value); };
        const off = on(EVENTS.PACK_MODS, data => { if (data.id === id) finish(resolve)(data.mods); });
        const timer = setTimeout(() => finish(reject)(new Error('El agente no respondió con los mods del pack.')), 20000);
        listPackwizMods(id).catch(finish(reject));
    });
}

/** Espera a que el pack cumpla `ready`. Un error del agente corta la espera. */
async function confirmed(id, name, ready) {
    let failure = null;
    const off = on(EVENTS.AGENT_ERROR, message => { failure = message; });
    try {
        const end = Date.now() + CONFIRM_MS;
        while (Date.now() < end) {
            await new Promise(resolve => setTimeout(resolve, 1200));
            const mods = await inventory(id);
            if (ready(mods)) return mods;
            if (failure) throw new Error(name + ': ' + failure);
        }
        throw new Error('El agente no confirmó ' + name + '. Revisá el registro del pack.');
    } finally { off(); }
}

/** Añade primero y quita después: si el JAR nuevo se rechaza, el anterior sigue en el pack. */
export async function applyChanges(id, adds, removals, progress) {
    let mods = await inventory(id);
    if (new Set(adds.map(asset => asset.name.toLowerCase())).size !== adds.length) {
        throw new Error('Hay varias versiones con el mismo nombre de archivo. Elegí una por mod.');
    }
    const clash = adds.find(asset => !installedAsset(asset, mods) &&
        mods.some(mod => mod.filename === 'mods/' + asset.name && !mod.missing_file && !removals.includes(mod.toml_path)));
    if (clash) throw new Error('Ya hay otro JAR con el nombre ' + clash.name + '. Revisá sus versiones.');
    for (const asset of adds) {
        if (installedAsset(asset, mods)) continue;
        progress('Añadiendo ' + asset.name + '…');
        if (asset.private) {
            await importAsset(id, asset);
        } else await addMod(id, asset.url, 'mods');
        mods = await confirmed(id, asset.name, list => installedAsset(asset, list));
    }
    for (const path of removals) {
        const present = mods.find(mod => mod.toml_path === path);
        if (!present || adds.some(asset => installedAsset(asset, mods) === present)) continue;
        progress('Quitando ' + present.filename + '…');
        await deleteFile(id, path, 'packwiz');
        mods = await confirmed(id, present.filename, list => !list.some(mod => mod.toml_path === path));
    }
    return mods;
}

async function importAsset(id, asset) {
    const hashes = await invoke('studio_import_asset', { org: asset.organization, repo: asset.repo, asset: asset.id, filename: asset.name, id });
    localStorage.setItem(hashKey(asset), hashes.join(','));
}

/** Los mods de una organización enlazan a su página, no a un repositorio suelto o privado. */
async function linkPages(id, plan) {
    for (const { asset, installed } of plan) {
        if (!asset.page || !installed || installed.website === asset.page) continue;
        await invoke('set_mod_website', { id, tomlPath: installed.toml_path, website: asset.page });
        await confirmed(id, asset.name, mods => mods.some(mod => mod.toml_path === installed.toml_path && mod.website === asset.page));
    }
}

export function initStudioSelection() {
    const field = id => document.getElementById('ps-' + id);
    const card = field('card'), scan = field('scan'), apply = field('apply'), list = field('list');
    const status = field('status'), studios = field('studios'), org = field('org'), auto = field('auto');
    const login = field('login');
    const cache = new Map();
    const library = document.getElementById('library-studio');
    // JAR que el agente rechazó: no se reintentan solos en cada revisión.
    const failed = new Set();
    let pack = null, run = 0, rows = [], busy = false, touched = false, checked = false;
    // Dos revisiones a la vez añadirían dos veces el mismo mod.
    let queue = Promise.resolve();
    const exclusive = task => { const next = queue.then(task); queue = next.catch(() => {}); return next; };

    const key = (name, id = pack) => 'lumineria.studio.' + name + '.' + encodeURIComponent(id);
    const discarded = id => new Set(load(key('descartados', id), '\n'));
    const known = () => load(STUDIOS, ',');
    // Activado mientras no se apague a mano en el pack.
    const automatic = id => localStorage.getItem(key('auto', id)) !== '';
    function selectedStudios(id) {
        const saved = localStorage.getItem(key('filtro', id));
        return typeof saved === 'string' ? saved.split(',').filter(Boolean) : known();
    }

    /** Lo que se quitó del pack a mano, desde donde sea, no se vuelve a incluir solo. */
    function remember(id, assets, mods) {
        const present = [...new Set(releaseChoices(assets).filter(asset => installedAsset(asset, mods) ||
            mods.some(mod => inMods(mod) && mod.filename === 'mods/' + asset.name)).map(family))];
        const offered = new Set(assets.map(family));
        const seen = load(key('incluidos', id), '\n');
        // Un pack vacío es uno recién creado, no uno al que le quitaron todo.
        const removed = mods.length ? seen.filter(name => offered.has(name) && !present.includes(name)) : [];
        if (removed.length) {
            localStorage.setItem(key('descartados', id), [...new Set([...discarded(id), ...removed.map(familyKey)])].join('\n'));
        }
        const missing = mods.length ? seen.filter(name => !offered.has(name)) : [];
        localStorage.setItem(key('incluidos', id), [...new Set([...present, ...missing])].join('\n'));
    }

    /** Comprueba con el propio JAR si cada mod nuevo sirve para el pack. */
    async function evaluate(id, assets, mods) {
        const server = serversStore.get().find(item => item.id === id);
        const target = [server?.server_type, server?.mc_version].join(' ');
        const verdictKey = asset => 'lumineria.studio.compatible.' + target + '.' + assetKey(asset);
        const supported = asset => ({ si: true, no: false })[localStorage.getItem(verdictKey(asset))];
        remember(id, assets, mods);
        const skip = discarded(id);
        const pending = planSelection(assets, mods, skip, supported).filter(item => item.latest &&
            supported(item.asset) === undefined && !skip.has(assetKey(item.asset)) && !skip.has(familyKey(item.family)));
        for (const { asset } of pending) {
            try {
                const ok = await invoke('studio_asset_supported', { org: asset.organization, repo: asset.repo, asset: asset.id,
                    loader: server?.server_type || '', minecraft: server?.mc_version || '' });
                if (typeof ok === 'boolean') localStorage.setItem(verdictKey(asset), ok ? 'si' : 'no');
            } catch (e) { console.warn('No se pudo comprobar ' + asset.name, e); }
        }
        return planSelection(assets, mods, skip, supported);
    }

    /** Repone lo perdido y, si está activado, incluye y actualiza. Un fallo no frena al resto. */
    async function synchronize(id, plan, progress) {
        const auto = automatic(id);
        const items = plan.filter(item => (item.repair || item.moved || (auto && (item.include || item.replaces))) &&
            !failed.has(id + assetKey(item.asset)));
        const done = { repaired: [], included: [], updated: [], errors: [] };
        const links = auto && scan.dataset.pages === 'true';
        const pages = links && plan.some(({ asset, installed }) => asset.page && installed && installed.website !== asset.page);
        if (!(items.length || pages) || busyStore.get()) return done;
        busy = true;
        update();
        try {
            for (const item of items) {
                try {
                    if (item.moved) {
                        progress('Cambiando el enlace de ' + item.asset.name + '…');
                        await importAsset(id, item.asset);
                        await confirmed(id, item.asset.name, mods => mods.some(mod => !mod.github_release && installedAsset(item.asset, [mod])));
                    } else await applyChanges(id, [item.asset], item.repair || !item.replaces ? [] : [item.replaces], progress);
                    done[item.repair || item.moved ? 'repaired' : item.replaces ? 'updated' : 'included'].push(item.asset.name);
                } catch (e) {
                    failed.add(id + assetKey(item.asset));
                    done.errors.push(String(e));
                }
            }
            // También los recién añadidos, que todavía no tienen página.
            if (links) {
                const mods = await inventory(id);
                await linkPages(id, plan.map(item => ({ asset: item.asset, installed: installedAsset(item.asset, mods) })));
            }
        } catch (e) {
            done.errors.push(String(e));
        } finally {
            busy = false;
            update();
        }
        return done;
    }
    const summarize = done => [
        ['Reparado: ', done.repaired], ['Incluido: ', done.included], ['Actualizado: ', done.updated],
    ].filter(([, names]) => names.length).map(([text, names]) => text + names.join(', ') + '. ').join('') +
        done.errors.map(error => error + ' ').join('');
    const changed = done => done.repaired.length + done.included.length + done.updated.length > 0;

    function changes() {
        return {
            adds: rows.filter(row => row.box.checked && !row.installed).map(row => row.asset),
            removals: [...new Set(rows.flatMap(row => [
                !row.box.checked && row.installed ? row.installed.toml_path : null,
                row.box.checked ? row.replaces : null,
            ]).filter(Boolean))],
        };
    }
    function update() {
        const { adds, removals } = changes();
        apply.classList.toggle('hidden', !rows.length);
        apply.disabled = busy || (!adds.length && !removals.length);
        scan.disabled = busy;
        rows.forEach(row => { row.box.disabled = busy; });
    }
    function reset() {
        run++;
        rows = [];
        touched = false;
        list.replaceChildren();
        status.textContent = '';
        login.classList.add('hidden');
        update();
    }

    function toggle(row) {
        touched = true;
        const siblings = rows.filter(other => other !== row && other.family === row.family);
        // Dos versiones del mismo mod no pueden convivir en el pack.
        if (row.box.checked) siblings.forEach(other => { other.box.checked = false; });
        // Rechazar una actualización conserva la versión que ya estaba.
        else if (row.replaces) siblings.forEach(other => { other.box.checked = Boolean(other.installed); });
        const keys = discarded();
        if (row.box.checked) {
            keys.delete(assetKey(row.asset));
            keys.delete(familyKey(row.family));
        } else {
            keys.add(assetKey(row.asset));
            // Sin otra versión en el pack, se descarta el mod y no solo esta entrega.
            if (!row.replaces) keys.add(familyKey(row.family));
        }
        localStorage.setItem(key('descartados'), [...keys].join('\n'));
        update();
    }
    function render(plan) {
        touched = false;
        rows = plan.map(item => {
            const { asset } = item;
            const box = h('input', { type: 'checkbox' });
            box.checked = item.wanted;
            const note = item.installed ? 'en el pack' : item.replaces ? 'actualización disponible' : '';
            const row = { ...item, box, label: h('label', { className: 'row' }, box, h('span', {}, asset.name),
                h('small', {}, [source(asset), asset.tag, asset.private && 'privado', note].filter(Boolean).join(' · '))) };
            box.onchange = () => toggle(row);
            return row;
        });
        list.replaceChildren(...rows.map(row => row.label));
        update();
    }

    async function releases(name, fresh) {
        const saved = cache.get(name);
        if (!fresh && saved && Date.now() - saved.time < CACHE_MS) return saved;
        const repos = await invoke('studio_repositories', { org: name });
        const organization = name.split('/')[0];
        const found = await Promise.all(repos.map(repo => invoke('studio_assets', { org: organization, repo: repo.name })));
        const result = {
            time: Date.now(),
            empty: repos.filter((_, i) => !found[i].length).map(repo => repo.name),
            assets: repos.flatMap((repo, i) => found[i].map(asset => ({ ...asset, organization,
                page: name.includes('/') ? null : 'https://github.com/' + organization, repo: repo.name, private: repo.private }))),
        };
        cache.set(name, result);
        return result;
    }

    async function work(id, adds, removals) {
        busy = true;
        update();
        try {
            await applyChanges(id, adds, removals, text => { if (pack === id) status.textContent = text; });
            return true;
        } catch (e) {
            if (pack === id) status.textContent = String(e);
            return false;
        } finally {
            busy = false;
            update();
        }
    }

    async function refresh(fresh = false, manual = fresh) {
        if (!pack) return;
        reset();
        const mine = run, id = pack;
        if (scan.dataset.supported !== 'true') { status.textContent = 'Actualizá el agente para usar los mods del estudio.'; return; }
        const names = selectedStudios(id);
        if (!names.length) { status.textContent = 'Escribí tu organización de GitHub y pulsá Añadir estudio.'; return; }
        status.textContent = 'Buscando los mods del estudio…';
        try {
            if (!await invoke('studio_session')) {
                if (mine !== run) return;
                login.classList.remove('hidden');
                status.textContent = 'Iniciá sesión en GitHub para ver los mods del estudio.';
                return;
            }
            const found = await Promise.all(names.map(name => releases(name, fresh)));
            if (mine !== run) return;
            const assets = found.flatMap(item => item.assets);
            const done = await exclusive(async () => {
                if (mine !== run) return null;
                if (manual) for (const asset of assets) failed.delete(id + assetKey(asset));
                const plan = await evaluate(id, assets, await inventory(id));
                if (mine !== run) return null;
                render(plan);
                const result = await synchronize(id, plan, text => { if (pack === id) status.textContent = text; });
                if (mine === run && changed(result)) render(await evaluate(id, assets, await inventory(id)));
                return result;
            });
            if (!done || mine !== run) return;
            const empty = found.flatMap(item => item.empty);
            status.textContent = summarize(done) + (changed(done) ? 'Probá el pack y publicalo. ' : '') + (rows.length ? 'Marcá los mods que querés en el pack y aplicá los cambios.' : 'El estudio aún no publicó JAR en sus releases.') +
                (empty.length ? ' Sin JAR publicado: ' + empty.join(', ') + '.' : '');
        } catch (e) { if (mine === run) status.textContent = String(e); }
    }

    /** Revisa todos los modpacks. El que está abierto se revisa en su propia página. */
    async function reviewAll(fresh) {
        if (busy || busyStore.get() || scan.dataset.supported !== 'true') return;
        const packs = serversStore.get().filter(server => server.has_pack && automatic(server.id) && selectedStudios(server.id).length);
        if (!packs.length) return;
        const notes = [];
        try {
            if (!await invoke('studio_session')) {
                library.textContent = 'Iniciá sesión en GitHub desde un modpack para incluir los mods del estudio.';
                return;
            }
            for (const { id, display_name: name } of packs) {
                if (id === pack) {
                    if (!touched) await refresh(fresh, false);
                    continue;
                }
                library.textContent = 'Revisando los mods del estudio en ' + name + '…';
                const found = await Promise.all(selectedStudios(id).map(studio => releases(studio, fresh)));
                const assets = found.flatMap(item => item.assets);
                const done = await exclusive(async () => {
                    // Se abrió mientras esperaba: ya lo revisa su página.
                    if (id === pack || !serversStore.get().some(server => server.id === id)) return null;
                    const plan = await evaluate(id, assets, await inventory(id));
                    return synchronize(id, plan, text => { library.textContent = name + ': ' + text; });
                });
                const text = done && summarize(done);
                if (text) notes.push(name + ' · ' + text);
            }
            library.textContent = notes.join(' ') || 'Mods del estudio al día.';
        } catch (e) { library.textContent = String(e); }
    }

    function showStudios() {
        const chosen = selectedStudios();
        studios.replaceChildren(...[...new Set([...known(), ...chosen])].map(name => {
            const box = h('input', { type: 'checkbox' });
            box.checked = chosen.includes(name);
            box.onchange = () => {
                const names = selectedStudios().filter(item => item !== name);
                localStorage.setItem(key('filtro'), (box.checked ? [...names, name] : names).join(','));
                refresh();
            };
            return h('label', { className: 'row' }, box, h('span', {}, name));
        }));
    }

    field('org-add').onclick = async () => {
        const name = org.value.trim();
        if (!name || busy) return;
        const same = item => item.toLowerCase() === name.toLowerCase();
        try {
            await invoke('studio_repositories', { org: name });
        } catch (e) { status.textContent = String(e); return; }
        localStorage.setItem(STUDIOS, [name, ...known().filter(item => !same(item))].join(','));
        localStorage.setItem(key('filtro'), [...selectedStudios().filter(item => !same(item)), name].join(','));
        org.value = '';
        showStudios();
        await refresh();
    };
    scan.onclick = () => refresh(true);
    auto.onchange = () => {
        localStorage.setItem(key('auto'), auto.checked ? 'si' : '');
        if (auto.checked) return refresh(true);
    };
    login.onclick = async () => {
        login.disabled = true;
        const off = await listen('studio-login-code', ({ payload }) => {
            status.textContent = 'Escribí este código en la página de GitHub que se abrió: ' + payload;
            invoke('plugin:shell|open', { path: DEVICE_URL }).catch(() => { status.textContent += ' (' + DEVICE_URL + ')'; });
        });
        try {
            status.textContent = 'Pidiendo un código a GitHub…';
            await invoke('studio_login');
            await refresh(true);
        } catch (e) { status.textContent = String(e); }
        finally { off(); login.disabled = false; }
    };
    apply.onclick = async () => {
        const { adds, removals } = changes(), id = pack;
        if (busy || (!adds.length && !removals.length)) return;
        const summary = [
            ...adds.map(asset => 'Incluir ' + asset.name + (asset.private ? ' (los jugadores podrán descargarlo al publicar)' : '')),
            ...removals.map(path => 'Quitar ' + path.replace(/^mods\/|\.pw\.toml$/g, '')),
        ].join('\n');
        if (!await showConfirm(summary, 'Aplicar cambios a ' + id) || pack !== id || busy) return;
        const ok = await exclusive(() => work(id, adds, removals));
        if (pack !== id) return refresh();
        if (!ok) return;
        await refresh();
        status.textContent = 'Cambios aplicados. Publicá el modpack para que lleguen al launcher.';
    };

    function show() {
        const { id } = currentServerStore.get();
        const server = serversStore.get().find(item => item.id === id);
        const next = server && (server.pack_only || server.has_pack || server.mod_source === 'packwiz') ? id : null;
        if (next === pack) return;
        pack = next;
        reset();
        card.classList.toggle('hidden', !pack);
        if (!pack) return;
        auto.checked = automatic(pack);
        showStudios();
        refresh();
    }
    currentServerStore.subscribe(show);
    serversStore.subscribe(show);
    // Una revisión por conexión, en cuanto se conocen los modpacks.
    serversStore.subscribe(servers => {
        if (!servers.length) checked = false;
        else if (!checked && scan.dataset.supported === 'true') { checked = true; reviewAll(false); }
    });
    const timer = setInterval(() => reviewAll(true), AUTO_MS);
    timer.unref?.();
}
