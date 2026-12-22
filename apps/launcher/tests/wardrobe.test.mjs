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
