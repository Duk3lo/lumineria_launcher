import test from 'node:test';
import assert from 'node:assert/strict';
import { serversStore, busyStore, runtimesStore, setOperationBusy, resetAppState } from '../src/js/core/appState.js';

test('setOperationBusy notifica una vez por cambio', () => {
    const vistos = [];
    const off = busyStore.subscribe((v) => vistos.push(v));
    setOperationBusy(true);
    setOperationBusy(true);
    setOperationBusy(false);
    off();
    assert.deepEqual(vistos, [true, false]);
});

test('resetAppState limpia servidores, runtimes y ocupado', () => {
    serversStore.set([{ id: 'x' }]);
    runtimesStore.set(['podman']);
    setOperationBusy(true);
    resetAppState();
    assert.deepEqual(serversStore.get(), []);
    assert.deepEqual(runtimesStore.get(), []);
    assert.equal(busyStore.get(), false);
});

test('current es una vista del store: refleja setCurrentServer y resetAppState', async () => {
    const { current, setCurrentServer, clearCurrentServer } = await import('../src/js/core/appState.js');
    setCurrentServer({ id: 's1', type: 'fabric', mcVersion: '1.21.1' });
    assert.equal(current.id, 's1');
    setCurrentServer({ icon: 'abc' });
    assert.equal(current.type, 'fabric');
    assert.equal(current.icon, 'abc');
    resetAppState();
    assert.equal(current.id, null);
    clearCurrentServer();
});
