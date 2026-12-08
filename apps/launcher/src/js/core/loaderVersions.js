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

/** Versión del loader de Fabric dentro de un `version_id` del catálogo (`fabric-0.20.1`), o `null`. */
export function fabricLoaderVersionOf(versionId) {
    const match = /^fabric-(\d+(?:\.\d+)+)$/.exec(versionId || '');
    return match ? match[1] : null;
}

/** Entrada de Fabric con `version_id` y `loader_version` normalizados, sin red; `null` si no se puede. */
export function normalizeFabricEntry(remote) {
    const loaderVersion = remote.loader_version || fabricLoaderVersionOf(remote.version_id);
    if (!loaderVersion || !remote.mc_version) return null;
    return {
        ...remote,
        loader_version: loaderVersion,
        version_id: `fabric-loader-${loaderVersion}-${remote.mc_version}`,
    };
}

// Fabric no usa instalador: el launcher crea el perfil con `ensure_fabric_profile`, que
// necesita `loader_version` y el id `fabric-loader-<loader>-<mc>` (el mismo del creador).
async function resolveFabricEntry(remote) {
    const known = normalizeFabricEntry(remote);
    if (known) return known;
    const res = await fetch(`https://meta.fabricmc.net/v2/versions/loader/${remote.mc_version}`);
    const list = res.ok ? await res.json() : [];
    const loaderVersion = list.find((v) => v.loader?.stable)?.loader?.version || list[0]?.loader?.version;
    if (!loaderVersion) {
        throw new Error(`No se encontró ninguna build de Fabric para Minecraft ${remote.mc_version}`);
    }
    return {
        ...remote,
        loader_version: loaderVersion,
        version_id: `fabric-loader-${loaderVersion}-${remote.mc_version}`,
    };
}

export async function resolveRemoteEntry(remote) {
    if ((remote.loader_name || '').toLowerCase() === 'fabric') return resolveFabricEntry(remote);
    if (remote.version_id && remote.loader_url) return remote;

    const resolved = await resolveLatestLoaderVersion(remote.loader_name, remote.mc_version);
    if (!resolved) {
        throw new Error(`No se encontró ninguna build de ${remote.loader_name} para Minecraft ${remote.mc_version}`);
    }
    return { ...remote, version_id: resolved.versionId, loader_url: resolved.loaderUrl };
}
/**
 * Campos de perfil (`version_id`, `loader_url`…) de una instancia propia con una versión
 * concreta del loader. En Forge, `loaderVersion` es el id completo de Maven (`<mc>-<forge>`).
 */
export function loaderProfileFields(type, mcVersion, loaderVersion) {
    if (type === 'fabric') {
        return { loader_version: loaderVersion, version_id: `fabric-loader-${loaderVersion}-${mcVersion}` };
    }
    if (type === 'neoforge') {
        return {
            loader_version: loaderVersion,
            version_id: `neoforge-${loaderVersion}`,
            loader_url: `https://maven.neoforged.net/releases/net/neoforged/neoforge/${loaderVersion}/neoforge-${loaderVersion}-installer.jar`,
        };
    }
    if (type === 'forge') {
        const forgeOnly = loaderVersion.startsWith(`${mcVersion}-`)
            ? loaderVersion.slice(mcVersion.length + 1)
            : loaderVersion;
        return {
            loader_version: loaderVersion,
            version_id: `${mcVersion}-forge-${forgeOnly}`,
            loader_url: `https://maven.minecraftforge.net/net/minecraftforge/forge/${loaderVersion}/forge-${loaderVersion}-installer.jar`,
        };
    }
    return { version_id: mcVersion };
}
