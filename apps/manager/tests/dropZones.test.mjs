import test from 'node:test';
import assert from 'node:assert/strict';
import { autoFolder } from '../src/js/ui/serverDetail/dropZones.js';

test('respeta el destino inicial de los shaders al arrastrar un ZIP', () => {
    assert.equal(autoFolder('luz.zip', 'lumineria-defaults/shaderpacks'), 'lumineria-defaults/shaderpacks');
    assert.equal(autoFolder('textura.zip', 'mods'), 'resourcepacks');
});
