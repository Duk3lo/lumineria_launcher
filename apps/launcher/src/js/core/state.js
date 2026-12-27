import { invoke } from './tauri.js';
import { resolveRemoteEntry, resetLoaderVersionsCache } from './loaderVersions.js';

import { createStore } from './store.js';

// Estado de la app en stores pequeños (get/set/subscribe). Fuera de este módulo
// se lee con los getters y se escucha con `store.subscribe`.
export const profilesStore = createStore({});
export const selectedProfileStore = createStore(null);
export const sessionStore = createStore(null);
export const accountsStore = createStore({ accounts: [], activeId: null });
export const settingsStore = createStore({ ramMinMb: 1024, ramMaxMb: 4096, javaArgsExtra: "" });

export const getProfiles = () => profilesStore.get();
export const getSelectedProfileId = () => selectedProfileStore.get();
export const getAuthSession = () => sessionStore.get();
export const getAccounts = () => accountsStore.get().accounts;
export const getActiveAccountId = () => accountsStore.get().activeId;
export const getSettings = () => settingsStore.get();

let baseDirectoryCache = null;


export async function loginMicrosoftLegacy() {
    return invoke('ms_legacy_login');
}

const AUTO_SYNC_INTERVAL_MS = 24 * 60 * 60 * 1000;

function debeSincronizarCatalogo() {
    try {
        const last = parseInt(localStorage.getItem('lumineria.lastCatalogSync') || '0', 10);
        return (Date.now() - last) >= AUTO_SYNC_INTERVAL_MS;
    } catch {
        return true;
    }
}

export function sessionNeedsRefresh(session = getAuthSession()) {
    if (!session || session.userType !== 'msa') return false;
    return !session.expiresAt || session.expiresAt <= Math.floor(Date.now() / 1000) + 60;
}

let refreshing = null;

/** Renueva la sesión si venció. Las llamadas simultáneas comparten la misma renovación. */
export function ensureFreshSession() {
    refreshing ??= refreshSession().finally(() => { refreshing = null; });
    return refreshing;
}

async function refreshSession() {
    if (!sessionNeedsRefresh()) return getAuthSession();
    const actual = getAuthSession();
    if (actual.temporary || !actual.refreshToken) throw new Error('Iniciá sesión de nuevo.');
    const renovada = await restoreAccounts();
    if (accountId(actual) !== accountId(renovada) || sessionNeedsRefresh(renovada)) {
        throw new Error('La sesión cambió. Volvé a intentar.');
    }
    return renovada;
}

export async function fetchProfiles() {
    const baseDir = await getBaseDirectory();
    const before = getProfiles();
    const loaded = await invoke('load_profiles', { baseDir });
    if (!loaded || Array.isArray(loaded) || typeof loaded !== 'object') throw new Error('Perfiles inválidos.');
    const current = getProfiles();
    if (current !== before) {
        for (const id of Object.keys(before)) if (!Object.hasOwn(current, id)) delete loaded[id];
        for (const [id, profile] of Object.entries(current)) if (before[id] !== profile) loaded[id] = profile;
    }
    return profilesStore.set(loaded);
}
export async function saveProfileToDisk(profileId, profileData) {
    const baseDir = await getBaseDirectory();
    await invoke('save_profile', { baseDir, profileId, profileData });
    profilesStore.update(p => ({ ...p, [profileId]: profileData }));
}

export function setProfileSelection(id) {
    selectedProfileStore.set(id);
}

export async function getBaseDirectory() {
    if (!baseDirectoryCache) {
        baseDirectoryCache = await invoke('get_default_path');
    }
    return baseDirectoryCache;
}
export async function getInstanceDir(profileId) {
    const profile = getProfiles()[profileId];
    if (!profile || profile.is_local === true) {
        return await invoke('get_minecraft_default_path');
    }
    const baseDir = await getBaseDirectory();
    return `${baseDir}/instances/${profileId}`;
}

export async function resetInstanceLibraries(profileId) {
    const instanceDir = await getInstanceDir(profileId);
    await invoke('reset_instance_libraries', { instanceDir });
}

export async function loadSettings() {
    const baseDir = await getBaseDirectory();
    return settingsStore.set(await invoke('load_settings', { baseDir }));
}

export async function saveSettings(partialSettings) {
    const baseDir = await getBaseDirectory();
    const settings = settingsStore.update(s => ({ ...s, ...partialSettings }));
    await invoke('save_settings', { baseDir, settings });
    return settings;
}

export async function getSystemRamMb() {
    return await invoke('get_system_ram_mb');
}

export async function getInstanceStatus(profileId) {
    const instanceDir = await getInstanceDir(profileId);
    return await invoke('get_instance_status', { instanceDir });
}

export async function listMods(profileId) {
    const instanceDir = await getInstanceDir(profileId);
    return await invoke('list_mods', { instanceDir });
}

export async function toggleMod(profileId, filename, enable) {
    const instanceDir = await getInstanceDir(profileId);
    return await invoke('toggle_mod', { instanceDir, filename, enable });
}

export function setAuthSession(session) {
    sessionStore.set(session);
}

export async function loginOffline(username) {
    return await invoke('offline_login', { username });
}

export async function loginMicrosoftStart() {
    return await invoke('ms_login_start');
}

export function accountId(session) {
    return session ? `${session.userType}:${session.uuid}` : null;
}

function applyStore(store) {
    const accounts = store?.accounts ?? [];
    const activeId = store?.activeId ?? null;
    accountsStore.set({ accounts, activeId });
    return sessionStore.set(accounts.find(a => accountId(a) === activeId) ?? null);
}

export async function fetchAccounts() {
    const anterior = accountsStore.get();
    const store = await invoke('list_accounts');
    if (accountsStore.get() === anterior) applyStore(store);
    return getAccounts();
}

export async function restoreAccounts() {
    const anterior = accountsStore.get();
    const store = await invoke('restore_accounts');
    return accountsStore.get() === anterior ? applyStore(store) : getAuthSession();
}

export async function addAccount(session) {
    try {
        return applyStore(await invoke('add_account', { session }));
    } catch (error) {
        if (error.kind !== 'keyring' || session.userType !== 'msa') throw error;
        const activeId = accountId(session);
        const accounts = getAccounts().filter(a => accountId(a) !== activeId && !a.temporary);
        return applyStore({ accounts: [...accounts, { ...session, temporary: true }], activeId });
    }
}

export async function removeAccount(id) {
    if (getAccounts().some(a => accountId(a) === id && a.temporary)) {
        const accounts = getAccounts().filter(a => accountId(a) !== id);
        return applyStore({ accounts, activeId: accountId(accounts[0]) });
    }
    return applyStore(await invoke('remove_account', { id }));
}

export async function setActiveAccount(id) {
    return applyStore(await invoke('set_active_account', { id }));
}

export async function deleteVanillaVersion(versionId) {
    const baseDir = await getBaseDirectory();
    return await invoke('delete_vanilla_version', { baseDir, versionId });
}

export async function getInstalledVanillaVersions() {
    const baseDir = await getBaseDirectory();
    return await invoke('get_installed_vanilla_versions', { baseDir });
}

export async function cleanupOldVersion(profileId) {
    const baseDir = await getBaseDirectory();
    return await invoke('cleanup_old_version', { baseDir, profileId });
}

export async function loginMicrosoftPoll(deviceCode, interval, expiresIn, generation) {
    return await invoke('ms_login_poll', { deviceCode, interval, expiresIn, generation });
}


export async function deleteProfileFromDisk(profileId) {
    const baseDir = await getBaseDirectory();
    await invoke('delete_profile', { baseDir, profileId });
    profilesStore.update(({ [profileId]: _borrado, ...resto }) => resto);
}

// La mezcla con el catálogo oficial vive en Rust (sync_profiles_from_catalog);
// aquí solo se limita la frecuencia y se recargan los perfiles.
export async function syncInstalledProfilesFromDatabase() {
    if (!debeSincronizarCatalogo()) return;

    let updated;
    try {
        const baseDir = await getBaseDirectory();
        updated = await invoke('sync_profiles_from_catalog', { baseDir });
    } catch (e) {
        console.warn('No se pudo comprobar actualizaciones del catálogo:', e);
        return;
    }

    try {
        localStorage.setItem('lumineria.lastCatalogSync', String(Date.now()));
    } catch (e) {
        console.warn('No se pudo guardar la marca de sincronización del catálogo:', e);
    }

    resetLoaderVersionsCache();
    if (updated.length) await fetchProfiles();
}

export async function syncSingleProfileFromDatabase(id) {
    let database;
    try {
        const baseDir = await getBaseDirectory();
        database = await invoke('fetch_official_modpacks', { baseDir });
    } catch (e) {
        throw new Error("No se pudo conectar al servidor para actualizar.");
    }

    let remote = database[id];
    if (!remote) throw new Error("Esta instancia no existe en la base de datos oficial.");

    resetLoaderVersionsCache();
    remote = await resolveRemoteEntry(remote);

    const local = getProfiles()[id];
    let changed = false;
    const merged = { ...local, is_official: true };

    const FIELDS_TO_SYNC = ['bridge', 'title', 'mc_version', 'version_id', 'java_version', 'loader_name', 'loader_url', 'loader_version', 'packwiz_url', 'image'];

    const versionChanged = remote.version_id !== local.version_id;
    const loaderChanged = remote.loader_name !== local.loader_name;
    const javaChanged = remote.java_version !== local.java_version;

    for (const field of FIELDS_TO_SYNC) {
        if (remote[field] !== undefined && JSON.stringify(remote[field]) !== JSON.stringify(local[field])) {
            merged[field] = remote[field];
            changed = true;
        }
    }

    if (versionChanged || loaderChanged || javaChanged) {
        try {
            const instanceDir = await getInstanceDir(id);
            await invoke('cleanup_old_version', { instanceDir, oldVersionId: local.version_id });
        } catch (e) {
            console.warn(`No se pudo limpiar la versión anterior de ${id}:`, e);
        }
    }

    await saveProfileToDisk(id, merged);
    return changed;
}

export async function cancelMicrosoftLogin() {
    return await invoke('cancel_ms_login');
}