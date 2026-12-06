// Pruebas del estado único de instancias (sin Tauri real: se simula window.__TAURI__).
import test from 'node:test';
import assert from 'node:assert/strict';

const handlers = {};
globalThis.window = {
    __TAURI__: {
        event: { listen: async (name, fn) => { handlers[name] = fn; } },
        core: { invoke: async (cmd) => (cmd === 'running_instance_ids' ? ['ya-abierta'] : null) },
    },
};
const st = await import('../src/js/core/instanceState.js');

test('game-started y game-stopped mandan sobre la fase', () => {
    st.initInstanceState();
    handlers['game-started']({ payload: { id: 'a' } });
    assert.equal(st.isRunning('a'), true);
    handlers['game-stopped']({ payload: { id: 'a' } });
    assert.equal(st.isRunning('a'), false);
    assert.equal(st.getInstanceState('a').phase, 'idle');
});

test('al arrancar se recuperan las instancias ya abiertas', async () => {
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(st.isRunning('ya-abierta'), true);
});

test('syncing cuenta como ocupado pero no como jugando', () => {
    st.setPhase('b', 'syncing');
    assert.equal(st.isBusy('b'), true);
    assert.equal(st.isRunning('b'), false);
    st.setPhase('b', 'idle');
    assert.equal(st.isBusy('b'), false);
});

test('subscribeInstance avisa solo de cambios reales', () => {
    const vistos = [];
    const off = st.subscribeInstance((id, s) => vistos.push(`${id}:${s.phase}`));
    st.setPhase('c', 'preparing');
    st.setPhase('c', 'preparing');
    st.setPhase('c', 'idle');
    off();
    assert.deepEqual(vistos, ['c:preparing', 'c:idle']);
});
