import test from 'node:test';
import assert from 'node:assert/strict';

test('se puede dibujar una fila con un paquete instalado', async () => {
    const elements = {};
    function element() {
        return {
            style: {}, dataset: {}, children: [],
            addEventListener() {}, setAttribute() {},
            appendChild(node) { this.children.push(node); },
            append(...nodes) { this.children.push(...nodes); },
            replaceChildren(...nodes) { this.children = nodes; },
        };
    }
    global.document = {
        createElement: element, createElementNS: element, addEventListener() {},
        getElementById: id => elements[id] ??= element(),
    };
    global.window = { __TAURI__: { core: { invoke: cmd => cmd === 'list_resource_packs'
        ? [{ filename: 'luz.zip', displayName: 'Luz', sizeKb: 1, enabled: true }] : '/local' } } };
    const { renderResourcePacksForInstance } = await import('../src/js/features/instances/resourcePacks.js');
    await renderResourcePacksForInstance('local');
    assert.match(elements['rp-list'].children[0].className, /mod-row/);
});

test('la exportación conserva el cargador y normaliza versiones de Forge', async () => {
    const { packDependencies } = await import('../src/js/features/instances/exportPack.js');
    const vanilla = { mc_version: '1.20.1' };
    assert.deepEqual(packDependencies(vanilla), { minecraft: '1.20.1' });
    assert.deepEqual(packDependencies({ ...vanilla, loader_name: 'Forge', loader_version: '1.20.1-47.4.32' }),
        { minecraft: '1.20.1', forge: '47.4.32' });
    assert.throws(() => packDependencies({ ...vanilla, loader_name: 'Fabric' }), /cargador/);
});

test('la copia excluye servidores publicados, juegos abiertos y versiones distintas', async () => {
    const { destinations } = await import('../src/js/features/instances/batch.js');
    const { setPhase } = await import('../src/js/core/instanceState.js');
    const p = { mc_version: '1.20.1', loader_name: 'Forge' };
    const profiles = { origen: p, libre: p, abierto: p, fabric: { ...p, loader_name: 'Fabric' },
        otra: { ...p, mc_version: '1.19' }, oficial: { ...p, is_official: true } };
    setPhase('abierto', 'running');
    assert.deepEqual(destinations(profiles, 'origen', 'mods').map(([id]) => id), ['libre']);
    assert.equal(destinations(profiles, 'origen', 'shaderpacks').length, 2);
});

test('los marcadores de carga son filas o tarjetas sin texto para el lector', async () => {
    const { placeholders } = await import('../src/js/ui/loading.js');
    const previous = global.document;
    global.document = { createElement: () => ({ setAttribute(k,v) { this[k] = v; } }) };
    try {
        const cards = placeholders(6, 'tile');
        assert.equal(cards.length, 6);
        assert.equal(cards[0]['aria-hidden'], 'true');
        assert.match(cards[0].className, /loading-tile/);
        assert.match(placeholders(1)[0].className, /loading-row/);
    } finally { global.document = previous; }
});

test('la importación por código admite solo invitaciones LUM completas', async () => {
    const { validInvitation } = await import('../src/js/features/explore/invitation.js');
    assert.equal(validInvitation('LUM-12345678-ABCD0000-FFFFFFFF'), true);
    for (const input of ['', 'LUM-AB', 'pack.zip', 'LUM-12345678-ABCD0000-FFFFFFFG']) {
        assert.equal(validInvitation(input), false);
    }
});
