import test from 'node:test';
import assert from 'node:assert/strict';
import { fetchAccounts, restoreAccounts, addAccount, getAuthSession, ensureFreshSession } from '../src/js/core/state.js';

const local = { userType: 'legacy', uuid: 'local' };
const antigua = { userType: 'msa', uuid: 'anterior', expiresAt: 1 };
const cuentas = a => ({ accounts: [a], activeId: a.userType + ':' + a.uuid });

test('una restauración tardía no sustituye una sesión nueva', async () => {
    const espera = Promise.withResolvers();
    global.window = { __TAURI__: { core: { invoke: cmd =>
        cmd === 'restore_accounts' ? espera.promise : cuentas(local) } } };
    const restaurando = restoreAccounts();
    await addAccount(local);
    espera.resolve(cuentas(antigua));
    await restaurando;
    assert.equal(getAuthSession(), local);
});

test('una cuenta expirada sin token no se entrega al juego', async () => {
    global.window = { __TAURI__: { core: { invoke: () => cuentas(antigua) } } };
    await fetchAccounts();
    await assert.rejects(ensureFreshSession(), /sesión/);
});

test('cancelar mientras llega el código de Microsoft impide iniciar el sondeo', async () => {
    global.document = { getElementById: () => null, addEventListener() {} };
    const espera = Promise.withResolvers();
    const llamadas = [];
    window.__TAURI__.core.invoke = cmd => {
        llamadas.push(cmd);
        if (cmd === 'ms_login_start') return espera.promise;
        if (cmd === 'ms_login_poll') throw new Error('No se debe sondear');
    };
    const auth = await import('../src/js/features/auth/auth.js');
    const inicio = auth.handleMicrosoftLogin();
    await auth.handleMicrosoftLoginCancel();
    espera.resolve({ expiresIn: 60 });
    await inicio;
    assert.ok(!llamadas.includes('ms_login_poll'));
});

test('un fallo temporal de renovación conserva la cuenta y permite reintentar', async () => {
    const expirada = { ...antigua, refreshToken: 'simulado' };
    const renovada = { ...expirada, expiresAt: Math.floor(Date.now()/1000) + 7200 };
    window.__TAURI__.core.invoke = cmd => {
        if (cmd === 'restore_accounts') throw new Error('Sin red');
        return cuentas(expirada);
    };
    await fetchAccounts();
    await assert.rejects(ensureFreshSession(), /Sin red/);
    assert.equal(getAuthSession(), expirada);
    window.__TAURI__.core.invoke = () => cuentas(renovada);
    assert.equal(await ensureFreshSession(), renovada);
});

test('solo abre la página de verificación de Microsoft y descarta el acceso cancelado', async () => {
    const auth = await import('../src/js/features/auth/auth.js');
    const urls = [];
    window.__TAURI__.shell = { open: url => urls.push(url) };
    const llamadas = [];
    const espera = Promise.withResolvers();
    window.__TAURI__.core.invoke = cmd => {
        llamadas.push(cmd);
        if (cmd === 'ms_login_start') return { verificationUri: 'https://www.microsoft.com/link', userCode: 'PRUEBA', expiresIn: 60 };
        if (cmd === 'ms_login_poll') return espera.promise;
    };
    const inicio = auth.handleMicrosoftLogin();
    await new Promise(resolve => setImmediate(resolve));
    await auth.handleMicrosoftLoginCancel();
    espera.resolve(antigua);
    await inicio;
    assert.deepEqual(urls, ['https://www.microsoft.com/link']);
    assert.ok(!llamadas.includes('add_account'));
});

test('sin llavero se puede usar la sesión actual sin guardarla en claro', async () => {
    window.__TAURI__.core.invoke = () => { throw { kind: 'keyring', message: 'Llavero bloqueado' }; };
    const cuenta = { userType: 'msa', username: 'Prueba', uuid: 'demo', expiresAt: 4102444800 };
    await addAccount(cuenta);
    assert.equal(getAuthSession().uuid, cuenta.uuid);
    assert.equal(getAuthSession().temporary, true);
});

test('rechaza una dirección de verificación ajena a Microsoft', async () => {
    const auth = await import('../src/js/features/auth/auth.js');
    const urls = [];
    window.__TAURI__.shell = { open: url => urls.push(url) };
    window.__TAURI__.core.invoke = () => ({ verificationUri: 'https://microsoft.com.example.org/link', userCode: 'PRUEBA' });
    await auth.handleMicrosoftLogin();
    assert.deepEqual(urls, []);
});

test('si falla la primera lectura, el selector puede reintentar', async () => {
    const auth = await import('../src/js/features/auth/auth.js');
    let intentos = 0;
    global.CustomEvent = class {};
    document.dispatchEvent = () => {};
    window.__TAURI__.core.invoke = () => {
        if (++intentos === 1) throw new Error('Archivo ilegible');
        return cuentas(local);
    };
    await auth.initAuth();
    await auth.handleAccountButton();
    assert.equal(intentos, 2);
    assert.equal(getAuthSession(), local);
});

test('cerrar con X y reabrir espera la cancelación anterior y descarta su respuesta', async () => {
    const auth = await import('../src/js/features/auth/auth.js');
    const cancelacion = Promise.withResolvers();
    const anterior = Promise.withResolvers();
    const activa = getAuthSession();
    let inicios = 0;
    const guardadas = [];
    window.__TAURI__.core.invoke = (cmd, args) => {
        if (cmd === 'cancel_ms_login') return cancelacion.promise;
        if (cmd === 'ms_login_start') {
            inicios++;
            return { verificationUri: 'https://www.microsoft.com/link', userCode: 'PRUEBA', expiresIn: 60 };
        }
        if (cmd === 'ms_login_poll') {
            if (inicios === 1) return anterior.promise;
            throw new Error('Microsoft (HTTP 500)');
        }
        if (cmd === 'add_account') guardadas.push(args);
    };
    const primero = auth.handleMicrosoftLogin();
    await new Promise(resolve => setImmediate(resolve));
    auth.closeLoginModal();
    auth.openLoginModal();
    const segundo = auth.handleMicrosoftLogin();
    await new Promise(resolve => setImmediate(resolve));
    const antesDeCancelar = inicios;
    cancelacion.resolve();
    anterior.resolve(antigua);
    await Promise.all([primero, segundo]);
    assert.equal(antesDeCancelar, 1);
    assert.equal(inicios, 2);
    assert.deepEqual(guardadas, []);
    assert.equal(getAuthSession(), activa);
});

test('solo el intento activo muestra el progreso de la autorización', async () => {
    const status = { style: {} };
    const original = document.getElementById;
    document.getElementById = id => id === 'login-status' ? status : null;
    const auth = await import('../src/js/features/auth/auth.js?progreso');
    let progreso;
    window.__TAURI__.event = { listen: async (_, callback) => { progreso = callback; } };
    auth.initLoginProgress();
    const espera = Promise.withResolvers();
    window.__TAURI__.core.invoke = (cmd, args) => {
        if (cmd === 'ms_login_start') return {
            generation: 3, verificationUri: 'https://www.microsoft.com/link', userCode: 'PRUEBA', expiresIn: 60
        };
        if (cmd === 'ms_login_poll') {
            assert.equal(args.generation, 3);
            return espera.promise;
        }
    };
    const inicio = auth.handleMicrosoftLogin();
    try {
        await new Promise(resolve => setImmediate(resolve));
        progreso({ payload: [3, 'Reintentando'] });
        progreso({ payload: [1, 'Anterior'] });
        assert.equal(status.innerText, 'Reintentando');
        await auth.handleMicrosoftLoginCancel();
        progreso({ payload: [3, 'Respuesta tardía'] });
        assert.match(status.innerText, /cancelado/);
    } finally {
        espera.resolve(antigua);
        await inicio;
        document.getElementById = original;
    }
});
