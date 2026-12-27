import test from 'node:test';
import assert from 'node:assert/strict';

const nodes = new Map();
const node = (id, textContent = '') => {
    if (!nodes.has(id)) nodes.set(id, { textContent, style: {}, classList: { toggle() {} }, replaceChildren() {} });
    return nodes.get(id);
};
node('.app-header .logo', 'LUMINERIA');
node('studio-name', 'Jugar ahora');
globalThis.window = {};
globalThis.localStorage = { getItem: () => null, setItem() {} };
globalThis.document = {
    title: 'Lumineria Launcher', getElementById: id => node(id), querySelector: selector => node(selector),
    documentElement: { style: { setProperty() {}, removeProperty() {} } }, createElement: () => ({}), addEventListener() {},
};
const { setPackBrand } = await import('../src/js/features/play/studio.js');

test('la marca del pack se aplica y al quitarla vuelve la del launcher', () => {
    setPackBrand(undefined);
    assert.equal(node('studio-name').textContent, 'Jugar ahora');
    setPackBrand({ name: 'Kondra', tagline: 'Hola' });
    assert.equal(node('studio-name').textContent, 'Kondra');
    assert.equal(node('.app-header .logo').textContent, 'Kondra');
    setPackBrand(null);
    assert.equal(node('studio-name').textContent, 'Jugar ahora');
    assert.equal(node('.app-header .logo').textContent, 'LUMINERIA');
    assert.equal(document.title, 'Lumineria Launcher');
});
