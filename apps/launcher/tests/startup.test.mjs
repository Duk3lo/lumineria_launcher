import test from 'node:test';
import assert from 'node:assert/strict';
import { fetchProfiles, getProfiles, saveProfileToDisk } from '../src/js/core/state.js';

test('un perfil creado durante un arranque lento no desaparece al terminar la lectura', async () => {
    const first = Promise.withResolvers();
    global.window = { __TAURI__: { core: { invoke: cmd => {
        if (cmd === 'load_profiles') return first.promise;
        if (cmd === 'get_default_path') return '/pruebas';
    } } } };
    const loading = fetchProfiles();
    await saveProfileToDisk('nuevo', { title: 'Demo' });
    first.resolve({ anterior: { title: 'Anterior' } });
    await loading;
    assert.equal(getProfiles().nuevo.title, 'Demo');
    assert.equal(getProfiles().anterior.title, 'Anterior');
});

test('un error de guardado no deja un perfil fantasma', async () => {
    window.__TAURI__.core.invoke = () => { throw new Error('Disco lleno'); };
    await assert.rejects(saveProfileToDisk('fallido', {}));
    assert.equal(getProfiles().fallido, undefined);
});
