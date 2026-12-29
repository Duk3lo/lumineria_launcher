import test from 'node:test';
import assert from 'node:assert/strict';

const storage = new Map();
globalThis.localStorage = {
    getItem: key => storage.get(key) ?? null,
    setItem: (key, value) => storage.set(key, value),
    removeItem: key => storage.delete(key),
};
globalThis.document = { getElementById: () => ({ value: 'wss://vps.example/ws?token=secreto' }) };
const calls = [], warnings = [];
let fail = false, tick;
globalThis.window = { __TAURI__: { core: { invoke: async cmd => {
    calls.push(cmd);
    if (fail) throw 'sin sesión';
} } } };
globalThis.setInterval = task => { tick = task; };
const { STATE } = await import('../src/js/core/state.js');
const { initGithubSession, setAgentSession, forgetAgentSessions } = await import('../src/js/features/github.js');

test('la sesión solo se renueva en los agentes que la usan', async () => {
    const welcome = initGithubSession(text => warnings.push(text));
    STATE.mode = 'remote';
    welcome(['github_login']);
    await tick();
    assert.deepEqual(calls, [], 'agente al que nunca se le dio');

    setAgentSession(true);
    assert.ok(![...storage.values()].join().includes('secreto'));
    await tick();
    assert.deepEqual(calls, ['github_renew']);

    STATE.mode = 'local';
    STATE.selectedFolder = '/otra';
    await tick();
    assert.equal(calls.length, 1, 'otro agente');

    STATE.mode = 'remote';
    welcome([]);
    await tick();
    assert.equal(calls.length, 1, 'agente antiguo');

    fail = true;
    welcome(['github_login']);
    await tick();
    await tick();
    assert.equal(warnings.length, 1, 'el mismo fallo se avisa una vez');

    forgetAgentSessions();
    const before = calls.length;
    await tick();
    assert.equal(calls.length, before);
});
