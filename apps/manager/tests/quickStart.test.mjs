import test from 'node:test';
import assert from 'node:assert/strict';

globalThis.localStorage = { getItem: () => null, setItem() {}, removeItem() {} };
globalThis.document = { getElementById: () => null, querySelectorAll: () => [], addEventListener() {} };
globalThis.window = { __TAURI__: { core: { invoke: async () => {} } }, addEventListener() {} };
const { onlyChoice } = await import('../src/js/ui/publishSettings.js');

const repo = (name, pages) => ({ name, pages });

test('elige el repositorio solo cuando no hay dudas', () => {
    const repos = [repo('a/packs', true), repo('a/mod', false)];
    assert.equal(onlyChoice(repos, {}), 'a/packs');
    assert.equal(onlyChoice([...repos, repo('a/otra', true)], {}), null, 'dos webs');
    assert.equal(onlyChoice([repo('a/mod', false)], {}), null, 'ninguna web');
    assert.equal(onlyChoice([], {}), null);
});

test('respeta el destino ya configurado', () => {
    const repos = [repo('a/packs', true), repo('a/mod', false)];
    assert.equal(onlyChoice(repos, { github_repo: 'a/mod' }), 'a/mod');
    assert.equal(onlyChoice(repos, { github_repo: 'b/ajeno' }), null);
    assert.equal(onlyChoice(repos, { ssh_host: 'yo@vps' }), null);
});
