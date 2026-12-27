import test from 'node:test';
import assert from 'node:assert/strict';

const storage = new Map();
globalThis.localStorage = { getItem: key => storage.has(key) ? storage.get(key) : null, setItem: (key, value) => storage.set(key, value) };
globalThis.window = {};
const { releaseChoices, installedAsset, planSelection, initStudioSelection } = await import('../src/js/ui/studioSelection.js');
const { emit, EVENTS } = await import('../src/js/core/events.js');
const { serversStore, setCurrentServer } = await import('../src/js/core/appState.js');

const sha = letter => letter.repeat(64);
const jar = (repo, tag, name, letter, updated = '2026-01-01', extra = {}) => ({
    organization: 'demo', repo, tag, name, updated, digest: 'sha256:' + sha(letter), private: false,
    url: 'https://github.com/demo/' + repo + '/releases/download/' + tag + '/' + name, ...extra,
});
const meta = (asset, letter) => ({ toml_path: 'mods/' + asset.name.replace('.jar', '.pw.toml'), filename: 'mods/' + asset.name, hash: sha(letter) });
const wanted = plan => plan.filter(item => item.wanted).map(item => item.asset);

test('reconoce el mismo JAR por su hash y prefiere la copia pública', () => {
    const publico = jar('publico', 'v1', 'mod.jar', 'a');
    const privado = jar('privado', 'v1', 'mod.jar', 'a', '2026-01-01', { private: true });
    const otro = jar('privado', 'v2', 'mod.jar', 'b');
    assert.deepEqual(releaseChoices([privado, { ...privado, name: 'mod-sources.jar' }, publico, otro]), [publico, otro]);
    const installed = { toml_path: 'mods/custom.pw.toml', hash: sha('a') };
    assert.equal(installedAsset(publico, [installed]), installed);
    assert.equal(installedAsset(otro, [installed]), undefined);
    assert.equal(installedAsset(publico, [{ ...installed, toml_path: 'config/mod.pw.toml' }]), undefined);
    assert.ok(installedAsset({ ...otro, digest: null }, [{ toml_path: 'mods/x.pw.toml', github_release: otro.url }]));
    const enlazado = { toml_path: 'mods/enlazado.pw.toml', hash: 'c'.repeat(128) };
    assert.equal(installedAsset(publico, [enlazado]), undefined);
    storage.set('lumineria.studio.hash.' + sha('a'), 'c'.repeat(128));
    assert.equal(installedAsset(publico, [enlazado]), enlazado);
    storage.clear();
});

test('un mod nuevo se propone, salvo que se descartara o tenga variantes', () => {
    const nuevo = jar('a', 'v2', 'a-2.0.jar', 'b', '2026-02-01'), viejo = jar('a', 'v1', 'a-1.0.jar', 'a');
    const variantes = [jar('b', 'v1', 'b-1.0-fabric.jar', 'c'), jar('b', 'v1', 'b-1.0-neoforge.jar', 'd')];
    assert.deepEqual(wanted(planSelection([viejo, nuevo, ...variantes], [], new Set())), [nuevo]);
    assert.deepEqual(wanted(planSelection([viejo, nuevo], [], new Set([sha('b')]))), []);
});

test('de un repo multiversión solo actualiza la variante instalada', () => {
    const base = ['fabric-mc1.20.1', 'fabric-mc1.21.1', 'neoforge-mc1.21.1'].map((v, i) => jar('base', 'latest', 'base-' + v + '-1.0.0.jar', 'abc'[i]));
    assert.deepEqual(wanted(planSelection(base, [], new Set())), []);
    assert.deepEqual(wanted(planSelection(base, [meta(base[1], 'd')], new Set())), [base[1]]);
});

test('un mod nuevo se incluye solo si está comprobado y no hay dudas', () => {
    const [f20, f21, neo] = ['fabric-mc1.20.1', 'fabric-mc1.21.1', 'neoforge-mc1.21.1'].map((v, i) => jar('base', 'latest', 'base-' + v + '-1.0.0.jar', 'abc'[i]));
    const base = [f20, f21, neo];
    const included = (sirven, mods = [], discarded = new Set()) =>
        planSelection(base, mods, discarded, asset => sirven.includes(asset)).filter(item => item.include).map(item => item.asset);
    assert.deepEqual(included([f21]), [f21]);
    assert.deepEqual(included([f20, f21]), [], 'dos variantes válidas: elige el dueño');
    assert.deepEqual(included([f21, neo], [meta(neo, 'c')]), [], 'ya está con otra variante');
    assert.deepEqual(included([f21], [], new Set(['familia:demo/base-fabric-mc1.21.1'])), [], 'descartado aunque cambie el hash');
    const solo = jar('solo', 'v1', 'solo-1.0.jar', 'd');
    assert.equal(planSelection([solo], [], new Set())[0].include, false, 'sin comprobar solo se propone');
    assert.deepEqual(wanted(planSelection([solo], [], new Set(), () => false)), []);
});

test('una versión nueva reemplaza a la instalada aunque esté en otro repo', () => {
    const copia = jar('publicos', 'mod-v1', 'mod-1.0.0-fabric-1.21.1.jar', 'a', '2026-03-01');
    const v1 = jar('mod', 'v1', 'mod-1.0.0.jar', 'a', '2026-01-01', { private: true });
    const v2 = jar('mod', 'v2', 'mod-1.1.0.jar', 'b', '2026-02-01', { private: true });
    const ajeno = jar('publicos', 'otro-v1', 'otro-1.0.0.jar', 'c', '2026-04-01');
    const instalados = [meta(copia, 'a'), meta(ajeno, 'c')];
    const plan = planSelection([copia, v1, v2, ajeno], instalados, new Set());
    assert.deepEqual(wanted(plan), [v2, ajeno]);
    assert.deepEqual(plan.filter(item => item.replaces).map(item => [item.asset, item.replaces]), [[v2, instalados[0].toml_path]]);
    assert.deepEqual(wanted(planSelection([copia, v1, v2, ajeno], instalados, new Set([sha('b')]))), [copia, ajeno]);
});

test('detecta un JAR resubido con el mismo nombre y otro hash', () => {
    const asset = jar('mod', 'v1', 'mod-1.0.0.jar', 'b');
    const instalado = { ...meta(asset, 'a'), github_release: asset.url };
    assert.equal(planSelection([asset], [instalado], new Set())[0].replaces, instalado.toml_path);
});

test('si la copia pública desaparece se pasa a la privada', () => {
    const publico = jar('publicos', 'mod-v1', 'mod-1.0.0-fabric-1.21.1.jar', 'a');
    const privado = jar('mod', 'v1', 'mod-1.0.0.jar', 'a', '2026-01-01', { private: true });
    const instalado = { ...meta(publico, 'a'), github_release: publico.url };
    const moved = assets => planSelection(assets, [instalado], new Set()).some(item => item.moved);
    assert.equal(moved([publico, privado]), false);
    assert.equal(moved([privado]), true);
    assert.equal(planSelection([privado], [meta(privado, 'a')], new Set())[0].moved, false, 'ya es propio');
});

test('un JAR perdido se repone solo si es exactamente el mismo', () => {
    const asset = jar('mod', 'v1', 'mod-1.0.0.jar', 'a');
    const perdido = { ...meta(asset, 'a'), missing_file: true };
    assert.equal(installedAsset(asset, [perdido]), undefined);
    assert.equal(planSelection([asset], [perdido], new Set())[0].repair, true);
    assert.equal(planSelection([asset], [{ ...perdido, hash: sha('b') }], new Set())[0].repair, false);
    assert.equal(planSelection([asset], [meta(asset, 'a')], new Set())[0].repair, false);
});

class Element {
    dataset = {}; children = []; style = {}; value = ''; hidden = false;
    classList = { add() {}, remove() {}, toggle() {} };
    focus() {}
    append(...children) { this.children.push(...children); }
    replaceChildren(...children) { this.children = children; }
    setAttribute(key, value) { this[key] = value; }
}
const until = async ready => { for (let i = 0; i < 100 && !ready(); i++) await new Promise(r => setTimeout(r, 50)); assert.ok(ready(), 'no llegó al estado esperado'); };

test('la página del pack propone, aplica, recuerda y actualiza sin mezclar packs', async () => {
    globalThis.Node = Element;
    const fields = new Map();
    const get = id => { if (!fields.has(id)) fields.set(id, new Element()); return fields.get(id); };
    globalThis.document = { createElement: () => new Element(), getElementById: get, addEventListener() {}, removeEventListener() {} };
    const field = id => get('ps-' + id);
    const v1 = jar('mod', 'v1', 'mod-1.0.jar', 'a'), v2 = jar('mod', 'v2', 'mod-2.0.jar', 'b', '2026-02-01');
    let published = [v1], reject = false, review;
    const packs = { uno: [], dos: [], tres: [], neo: [] }, calls = [];
    for (const id of ['uno', 'dos']) storage.set('lumineria.studio.auto.' + id, '');
    window.__TAURI__ = { core: { invoke: async (cmd, args) => {
        if (cmd === 'studio_session') return true;
        if (cmd === 'studio_repositories') return [{ name: 'mod', private: false }, { name: 'vacio', private: false }];
        if (cmd === 'studio_assets') return args.repo === 'mod' ? published : [];
        if (cmd === 'list_packwiz_mods') return emit(EVENTS.PACK_MODS, { id: args.id, mods: [...packs[args.id]] });
        if (cmd === 'studio_asset_supported') return args.loader === 'fabric';
        if (cmd === 'set_mod_website') {
            packs[args.id].find(mod => mod.toml_path === args.tomlPath).website = args.website;
            return;
        }
        calls.push(cmd);
        if (cmd === 'add_mod_packwiz') {
            if (reject) return setTimeout(() => emit(EVENTS.AGENT_ERROR, 'JAR incompatible'), 10);
            const asset = published.find(a => a.url === args.query);
            packs[args.id] = packs[args.id].filter(mod => mod.filename !== 'mods/' + asset.name);
            packs[args.id].push(meta(asset, asset.digest.at(-1)));
        }
        if (cmd === 'delete_packwiz_file') packs[args.id] = packs[args.id].filter(mod => mod.toml_path !== args.path);
    } } };
    storage.set('lumineria.studio.organization', 'demo');
    field('scan').dataset.supported = 'true';
    field('scan').dataset.pages = 'true';
    globalThis.setInterval = task => { review = task; return {}; };
    initStudioSelection();
    const rows = () => field('list').children;
    const box = name => rows().find(row => row.children[1].children[0] === name).children[0];
    const accept = async () => { const pending = field('apply').onclick(); get('confirm-modal')._finish(true); await pending; };

    serversStore.set([{ id: 'uno', has_pack: true, server_type: 'fabric' }, { id: 'dos', pack_only: true, server_type: 'fabric' }]);
    setCurrentServer({ id: 'uno' });
    await until(() => rows().length === 1);
    assert.equal(box('mod-1.0.jar').checked, true);
    assert.deepEqual(calls, [], 'nada cambia hasta aplicar');
    await until(() => field('status').textContent.includes('Sin JAR publicado: vacio'));
    await accept();
    assert.equal(packs.uno.length, 1);
    assert.equal(packs.dos.length, 0);

    setCurrentServer({ id: 'dos' });
    await until(() => rows().length === 1);
    box('mod-1.0.jar').checked = false;
    box('mod-1.0.jar').onchange();
    await field('scan').onclick();
    assert.equal(box('mod-1.0.jar').checked, false, 'recuerda lo desmarcado');

    setCurrentServer({ id: 'uno' });
    await until(() => rows().length === 1);
    published = [v2, v1];
    await field('scan').onclick();
    assert.deepEqual([box('mod-1.0.jar').checked, box('mod-2.0.jar').checked], [false, true]);
    box('mod-2.0.jar').checked = false;
    box('mod-2.0.jar').onchange();
    assert.equal(box('mod-1.0.jar').checked, true, 'rechazar la actualización conserva la versión actual');
    box('mod-2.0.jar').checked = true;
    box('mod-2.0.jar').onchange();

    packs.uno[0].missing_file = true;
    calls.length = 0;
    await field('scan').onclick();
    assert.deepEqual(calls, ['add_mod_packwiz'], 'repara sin activar nada');
    assert.match(field('status').textContent, /Reparado.*mod-1.0.jar/);
    assert.deepEqual(packs.uno.map(mod => mod.filename), ['mods/mod-1.0.jar']);

    calls.length = 0;
    reject = true;
    field('auto').checked = true;
    await field('auto').onchange();
    assert.deepEqual(packs.uno.map(mod => mod.filename), ['mods/mod-1.0.jar'], 'un rechazo conserva el anterior');
    assert.match(field('status').textContent, /JAR incompatible/);
    reject = false;
    await field('scan').onclick();
    assert.deepEqual(packs.uno.map(mod => mod.filename), ['mods/mod-2.0.jar']);
    assert.deepEqual(calls, ['add_mod_packwiz', 'add_mod_packwiz', 'delete_packwiz_file']);
    assert.match(field('status').textContent, /Actualizado: mod-2.0.jar/);
    assert.equal(packs.dos.length, 0);

    // Al abrir el Manager se incluye en todos los packs compatibles, sin entrar en ellos.
    setCurrentServer({ id: null });
    serversStore.set([]);
    serversStore.set([
        { id: 'tres', has_pack: true, display_name: 'Tres', server_type: 'fabric' },
        { id: 'neo', has_pack: true, display_name: 'Neo', server_type: 'neoforge' },
    ]);
    await until(() => packs.tres.length === 1);
    await until(() => get('library-studio').textContent.includes('Incluido'));
    assert.match(get('library-studio').textContent, /Tres · Incluido: mod-2.0/);
    assert.equal(packs.neo.length, 0, 'otro cargador');
    assert.equal(packs.tres[0].website, 'https://github.com/demo', 'enlaza a la organización');
    await review();
    assert.equal(packs.tres.length, 1);
    // Quitado a mano desde la lista de mods, con otro mod en el pack: no vuelve ni con otra versión.
    packs.tres = [{ toml_path: 'mods/otro.pw.toml', filename: 'mods/otro.jar', hash: sha('f') }];
    await review();
    published = [jar('mod', 'v3', 'mod-3.0.jar', 'c', '2026-03-01')];
    await review();
    assert.deepEqual(packs.tres.map(mod => mod.filename), ['mods/otro.jar']);
});
