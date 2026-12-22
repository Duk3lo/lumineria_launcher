import test from 'node:test';
import assert from 'node:assert/strict';
import { projectMode, matchesFilter, modeOptions } from '../src/js/features/projectMode.js';

test('la instancia mixta aparece en ambos filtros y una sola vez en Todo', () => {
    const projects = [{pack_only:true},{has_pack:true},{pack_only:false}];
    const list = filter => projects.filter(p => matchesFilter(p,filter)).map(projectMode);
    assert.deepEqual(list('all'), ['pack','both','server']);
    assert.deepEqual(list('packs'), ['pack','both']);
    assert.deepEqual(list('servers'), ['both','server']);
});

test('solo permite reactivar si existe un servidor y descarta cargadores incompatibles', () => {
    const pack = {pack_only:true, server_type:'fabric'};
    assert.deepEqual(modeOptions(pack), ['pack','both']);
    assert.ok(modeOptions({...pack,saved_server:true}).includes('server'));
    assert.deepEqual(modeOptions({server_type:'paper'}), []);
});
