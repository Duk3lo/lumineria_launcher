import test from 'node:test';
import assert from 'node:assert/strict';

test('consulta la organización y lanza la compilación del repositorio elegido', async () => {
    class Element { setAttribute() {} append() {} }
    globalThis.Node = Element;
    const fields = new Map();
    globalThis.document = { createElement: () => new Element(), addEventListener() {}, removeEventListener() {}, getElementById(id) {
        if (!fields.has(id)) fields.set(id, { value: '', style: {}, classList: { add() {}, remove() {}, toggle() {} }, focus() {}, replaceChildren(...options) {
            this.options = options;
            this.value = options[0]?.value || '';
        } });
        return fields.get(id);
    } };
    globalThis.Option = class { constructor(text, value) { Object.assign(this, { text, value }); } };
    const storage = new Map();
    globalThis.localStorage = { getItem: key => storage.get(key), setItem: (key, value) => storage.set(key, value) };
    const calls = [];
    globalThis.window = { __TAURI__: { core: { invoke: async (cmd, args) => {
        calls.push([cmd, args]);
        if (cmd === 'studio_repositories') return [{ name: 'mod', private: false }];
    } } } };
    const { initOrganization } = await import('../src/js/ui/studioOrganization.js');
    initOrganization();
    fields.get('st-org').value = 'demo';
    await fields.get('st-org-load').onclick();
    fields.get('st-repo').value = 'mod';
    fields.get('st-repo').onchange();
    assert.equal(fields.get('st-build').disabled, false);
    document.getElementById('st-tag').value = 'v1';
    const build = fields.get('st-build').onclick();
    fields.get('confirm-modal')._finish(true);
    await build;
    assert.deepEqual(calls.at(-1), ['studio_build', { org: 'demo', repo: 'mod', etiqueta: 'v1' }]);
    fields.get('st-org').oninput();
    assert.equal(fields.get('st-build').disabled, true);
});
