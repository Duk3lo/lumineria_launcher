import { invoke } from './tauri.js';

let neoforgeVersionsCache = null;
let forgeVersionsCache = null;

export function resetLoaderVersionsCache() {
    neoforgeVersionsCache = null;
    forgeVersionsCache = null;
}

export function mcVersionToNeoforgePrefix(mcVersion) {
    const parts = mcVersion.split('.');
    if (parts[0] === '1') {
        if (parts.length >= 3) return `${parts[1]}.${parts[2]}`;
        return `${parts[1]}.0`;
    }
    if (parts.length >= 3) return `${parts[0]}.${parts[1]}.${parts[2]}`;
    return `${parts[0]}.${parts[1]}.0`;
}

async function resolveLatestNeoforge(mcVersion) {
    if (!neoforgeVersionsCache) {
        neoforgeVersionsCache = await invoke('fetch_neoforge_versions');
    }
    const prefix = mcVersionToNeoforgePrefix(mcVersion);
    // El backend devuelve NeoForge de la más reciente a la más antigua.
    const build = neoforgeVersionsCache.find(v => v.startsWith(`${prefix}.`));
    if (!build) return null;

    console.log(`[loaderVersions] NeoForge más reciente para ${mcVersion}: ${build}`);
    return {
        versionId: `neoforge-${build}`,
        loaderUrl: `https://maven.neoforged.net/releases/net/neoforged/neoforge/${build}/neoforge-${build}-installer.jar`
    };
}

async function resolveLatestForge(mcVersion) {
    if (!forgeVersionsCache) {
        forgeVersionsCache = await invoke('fetch_forge_versions');
    }
    const versions = forgeVersionsCache[mcVersion] || [];
    if (versions.length === 0) return null;

    // El backend devuelve Forge de la más antigua a la más reciente.
    const full = versions[versions.length - 1];
    const forgeOnly = full.startsWith(`${mcVersion}-`) ? full.slice(mcVersion.length + 1) : full;
    console.log(`[loaderVersions] Forge más reciente para ${mcVersion}: ${forgeOnly}`);
    return {
        versionId: `${mcVersion}-forge-${forgeOnly}`,
        loaderUrl: `https://maven.minecraftforge.net/net/minecraftforge/forge/${full}/forge-${full}-installer.jar`
    };
}

export async function resolveLatestLoaderVersion(loaderName, mcVersion) {
    const name = (loaderName || '').toLowerCase();
    if (name === 'neoforge') return resolveLatestNeoforge(mcVersion);
    if (name === 'forge') return resolveLatestForge(mcVersion);
    return null;
}

export async function resolveRemoteEntry(remote) {
    if (remote.version_id && remote.loader_url) return remote;

    const resolved = await resolveLatestLoaderVersion(remote.loader_name, remote.mc_version);
    if (!resolved) {
        throw new Error(`No se encontró ninguna build de ${remote.loader_name} para Minecraft ${remote.mc_version}`);
    }
    return { ...remote, version_id: resolved.versionId, loader_url: resolved.loaderUrl };
}