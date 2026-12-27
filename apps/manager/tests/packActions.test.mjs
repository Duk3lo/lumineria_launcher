import test from 'node:test';
import assert from 'node:assert/strict';

class Element {
    dataset = {}; children = []; style = {}; listeners = {};
    classList = { add() {}, remove() {}, toggle() {} };
    focus() {}
    append(...children) { this.children.push(...children); }
    replaceChildren(...children) { this.children = children; }
    setAttribute(key, value) { this[key] = value; }
    addEventListener(type, listener) { this.listeners[type] = listener; }
}
globalThis.Node = Element;
const fields = new Map();
const get = id => { if (!fields.has(id)) fields.set(id, new Element()); return fields.get(id); };
globalThis.document = { createElement: () => new Element(), createElementNS: () => new Element(), createTextNode: text => text, body: new Element(), getElementById: get, addEventListener() {}, removeEventListener() {} };
globalThis.localStorage = { getItem: () => null, setItem() {} };
const calls = [];
globalThis.window = { __TAURI__: { core: { invoke: async (cmd, args) => { calls.push([cmd, args]); } } } };
const { packActions, setPackActionsSupported } = await import('../src/js/ui/packActions.js');
const { emit, on, EVENTS } = await import('../src/js/core/events.js');

const pack = (id, publication) => ({ id, display_name: id, has_pack: true, publication });
const texts = server => packActions(server).children.map(button => button.children[0]);

test('la tarjeta ofrece destacar, marca y publicar según el estado', async () => {
    assert.equal(packActions(pack('a')), null, 'agente antiguo');
    setPackActionsSupported(true);
    assert.equal(packActions({ ...pack('a'), has_pack: false }), null);
    const alDia = { key: 'a_web', featured: false, pending: false };
    assert.deepEqual(texts(pack('a', alDia)), ['☆ Destacar', 'Marca']);
    assert.deepEqual(texts(pack('a', { ...alDia, featured: true, pending: true })), ['★ Destacado', 'Marca', 'Publicar cambios']);

    let opened;
    on(EVENTS.OPEN_STUDIO, id => { opened = id; });
    packActions(pack('a', alDia)).children[1].onclick();
    assert.equal(opened, 'a');

    await packActions(pack('a', alDia)).children[0].onclick();
    assert.deepEqual(calls.pop(), ['set_pack_featured', { id: 'a', featured: true }]);
    assert.equal(packActions(pack('a', alDia)).children[0].disabled, 'true', 'espera al agente');
    assert.equal(packActions(pack('a', { ...alDia, featured: true })).children[0].disabled, undefined);
});

test('publicar usa la carpeta anterior y un error devuelve los botones', async () => {
    const server = pack('b', { key: 'b_web', featured: false, pending: true });
    const pending = packActions(server).children[2].onclick();
    get('confirm-modal')._finish(true);
    await pending;
    const [cmd, args] = calls.pop();
    assert.equal(cmd, 'publish_packwiz');
    assert.deepEqual([args.packKey, args.featured], ['b_web', null]);
    assert.equal(texts(server).at(-1), 'Publicando…');
    emit(EVENTS.AGENT_ERROR, 'fallo');
    assert.equal(texts(server).at(-1), 'Publicar cambios');

    // Sin publicar, destacar lo publica ya destacado.
    const nuevo = packActions(pack('c')).children[0].onclick();
    get('confirm-modal')._finish(true);
    await nuevo;
    assert.equal(calls.pop()[1].featured, true);
});
