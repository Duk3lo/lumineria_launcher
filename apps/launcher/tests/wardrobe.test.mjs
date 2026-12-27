import test from 'node:test';
import assert from 'node:assert/strict';
import { capeThumbnail } from '../src/js/features/wardrobe.js';

test('la miniatura muestra la cara de la capa, sin el atlas de los élitros', () => {
    const image = {};
    let crop;
    global.document = {createElement: () => ({getContext: () => ({drawImage: (...args) => {crop = args;}})})};
    const canvas = capeThumbnail(image);
    assert.equal(canvas.width, 10);
    assert.equal(canvas.height, 16);
    assert.deepEqual(crop,[image,1,1,10,16,0,0,10,16]);
});

test('el tiempo conserva fracciones de minuto y se separa por instancia', async () => {
    const {recordSession,playedMinutes} = await import('../src/js/core/instanceState.js');
    const values = new Map();
    global.localStorage = {getItem:k=>values.get(k),setItem:(k,v)=>values.set(k,v)};
    recordSession('cielo',1000,31000);
    recordSession('cielo',50000,82000);
    recordSession('otra',500,100);
    assert.equal(playedMinutes('cielo'),1);
    assert.equal(playedMinutes('otra'),0);
});

test('al abrir se ve la última skin y una sesión vencida se renueva sola', async () => {
    const saved = Object.fromEntries(['document', 'localStorage', 'window', 'Image', 'FileReader', 'Option'].map(k => [k, globalThis[k]]));
    const nodes = new Map();
    const make = () => ({ dataset: {}, style: {}, children: [], hidden: true, open: false, setAttribute() {}, append() {}, click() {},
        replaceChildren(...c) { this.children = c; }, querySelector: () => make(),
        getContext: () => ({ drawImage(image) { this.image = image; }, clearRect() {}, fillRect() {} }) });
    const node = id => { if (!nodes.has(id)) nodes.set(id, make()); return nodes.get(id); };
    const png = letter => 'data:image/png;base64,' + letter;
    const store = new Map([['lumineria.portrait.msa:1', JSON.stringify({ src: png('vieja'), model: 'slim' })]]);
    global.document = { documentElement: { dataset: {} }, createElement: make, getElementById: node };
    global.localStorage = { getItem: k => store.get(k) ?? null, setItem: (k, v) => store.set(k, v) };
    global.Option = class {};
    global.Image = class { width = 64; height = 64; async decode() {} };
    global.FileReader = class { readAsDataURL() { this.result = png('nueva'); queueMicrotask(() => this.onload()); } };
    const now = Math.floor(Date.now() / 1000);
    const session = { userType: 'msa', uuid: '1', refreshToken: 'r', expiresAt: now - 10 };
    const calls = [];
    const invoke = async cmd => {
        calls.push(cmd);
        if (cmd === 'restore_accounts') return { accounts: [{ ...session, expiresAt: now + 3600 }], activeId: 'msa:1' };
        if (cmd === 'minecraft_appearance') return { skins: [{ state: 'ACTIVE', variant: 'SLIM', url: 'u' }], capes: [] };
        if (cmd === 'texture_png') return [1];
    };
    global.window = { __TAURI__: { core: { invoke } } };
    try {
        const { accountFace, initWardrobe } = await import('../src/js/features/wardrobe.js');
        const { setAuthSession } = await import('../src/js/core/state.js');
        initWardrobe();
        assert.equal(accountFace('msa:1'), null);
        setAuthSession(session);
        for (let i = 0; i < 100 && !store.get('lumineria.portrait.msa:1').includes('nueva'); i++) {
            if (i === 1) assert.ok(accountFace('msa:1'), 'la skin guardada se muestra antes de consultar');
            await new Promise(r => setTimeout(r, 5));
        }
        assert.deepEqual(calls, ['restore_accounts', 'minecraft_appearance', 'texture_png']);
        assert.match(store.get('lumineria.portrait.msa:1'), /nueva/);
        setAuthSession(null);
    } finally { Object.assign(globalThis, saved); }
});
