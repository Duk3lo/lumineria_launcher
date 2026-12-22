import { getProfiles, getBaseDirectory, getInstanceDir, getAuthSession, getSettings, resetInstanceLibraries, saveProfileToDisk, sessionNeedsRefresh, ensureFreshSession, loginOffline, addAccount } from '../../core/state.js';
import { invoke, listen } from '../../core/tauri.js';
import { updateStatus, updateCardProgress, refreshCardStatus } from '../../ui/ui.js';
import { getInstanceState, isRunning, isPreparing, setPhase } from '../../core/instanceState.js';
import { showConfirm } from '../../ui/dialogs.js';
import { setInstancePreparing } from './instanceDetail.js';
import { revisarDependencias } from './dependencies.js';

const syncingInstances = new Set();

// Para cambiar de nombre hay que volver a lanzar la misma instancia con las mismas opciones.
const launchArgs = new Map();
const stopWaiters = new Map();
const STOP_TIMEOUT_MS = 15000;
let renameDialogOpen = false;

export function initRenameRequests() {
    listen('game-stopped', (e) => stopWaiters.get(e.payload.id)?.());
    listen('rename-request', (e) => handleRenameRequest(e.payload));
}

// El servidor pidió otro nombre. El launcher ya validó la petición; aquí solo se pregunta al jugador.
async function handleRenameRequest({ id, name }) {
    if (renameDialogOpen || !isRunning(id) || !launchArgs.has(id)) return;
    renameDialogOpen = true;
    try {
        const aceptar = await showConfirm(
            `El servidor te pide entrar como ${name}. ¿Cambiar y volver a jugar?`,
            'Cambiar nombre'
        );
        if (aceptar && isRunning(id)) await cambiarNombreYRelanzar(id, name);
    } catch (e) {
        updateStatus(`No se pudo cambiar el nombre: ${e}`);
    } finally {
        renameDialogOpen = false;
    }
}

async function cambiarNombreYRelanzar(profileId, name) {
    if (getAuthSession()?.authFlow !== 'offline') {
        updateStatus('Solo se puede cambiar el nombre de una cuenta sin premium.');
        return;
    }
    const launch = launchArgs.get(profileId);
    // Se registra la espera antes de pedir el cierre: el evento puede llegar antes que la respuesta.
    const parada = esperarParada(profileId);
    await invoke('kill_instance', { profileId });
    if (!await parada) throw new Error('El juego no se cerró a tiempo.');

    await addAccount(await loginOffline(name));
    updateStatus(`Volviendo a jugar como ${name}...`);
    await iniciarJuego(profileId, false, launch.isLocal, launch.localProfileData, { server: launch.server });
}

// Resuelve true cuando se cierra el juego, false si tarda demasiado.
function esperarParada(profileId) {
    return new Promise((resolve) => {
        const timer = setTimeout(() => {
            stopWaiters.delete(profileId);
            resolve(false);
        }, STOP_TIMEOUT_MS);
        stopWaiters.set(profileId, () => {
            clearTimeout(timer);
            stopWaiters.delete(profileId);
            resolve(true);
        });
    });
}

const cancelRequested = new Set();

export function requestCancelPreparation(profileId) {
    cancelRequested.add(profileId);
}

function checkCancelled(profileId) {
    if (cancelRequested.has(profileId)) {
        cancelRequested.delete(profileId);
        const err = new Error('Cancelado por el usuario');
        err.isCancelled = true;
        throw err;
    }
}

export { isSyncing } from '../../core/instanceState.js';

export async function sincronizarModpack(profileId, { silent = false } = {}) {
    const profile = getProfiles()[profileId];
    if (!profile || !profile.packwiz_url) return;
    if (syncingInstances.has(profileId)) return;

    syncingInstances.add(profileId);
    if (getInstanceState(profileId).phase === 'idle') setPhase(profileId, 'syncing');
    try {
        if (profile.is_official && profile.bridge?.mode === 'required') {
            await invoke('prepare_bridge', { id: profileId, enabled: true, preflight: true });
        }
        // Prueba la URL guardada y, si falla, la misma ruta en los demás espejos.
        const packUrl = await invoke('resolve_pack_url', { url: profile.packwiz_url });
        if (!packUrl) {
            const err = new Error('Sin conexión al servidor de mods.');
            err.isConnectionError = true;
            throw err;
        }

        const baseDir = await getBaseDirectory();
        const instanceDir = await getInstanceDir(profileId);
        const installersDir = `${baseDir}/installers`;

        await invoke('ensure_dir', { path: instanceDir });
        await invoke('ensure_dir', { path: installersDir });

        let javaPath = "java";
        if (profile.java_version) {
            try {
                javaPath = await invoke('verify_and_get_java', { version: profile.java_version, baseDir });
            } catch {
                await invoke('download_java_command', { version: profile.java_version, baseDir });
                javaPath = await invoke('verify_and_get_java', { version: profile.java_version, baseDir });
            }
        }

        const packwizUrl = "https://github.com/packwiz/packwiz-installer-bootstrap/releases/latest/download/packwiz-installer-bootstrap.jar";
        const packwizPath = `${installersDir}/packwiz-installer-bootstrap.jar`;

        if (!silent) updateStatus(`Sincronizando mods de ${profile.title}...`);
        await invoke('download_generic_file', { url: packwizUrl, destPath: packwizPath });
        await invoke('execute_jar', {
            javaPath,
            jarPath: packwizPath,
            args: ['-g', packUrl],
            workDir: instanceDir
        });

        await invoke('apply_shader_gpu_policy_command', {
            instanceDir,
            forceEnabled: !!getSettings().forceShaders
        });

        // Idioma, FOV…: valores iniciales del pack, solo la primera vez (si el pack los trae).
        try {
            await invoke('apply_pack_defaults', { instanceDir });
        } catch (e) {
            console.warn('No se pudieron aplicar los valores iniciales del pack:', e);
        }

        document.dispatchEvent(new CustomEvent('lumineria:mods-updated', { detail: { id: profileId } }));

        if (!silent) updateStatus(`Mods de ${profile.title} actualizados.`);
    } catch (e) {
        if (!silent) updateStatus(`Error sincronizando mods: ${e}`);
        throw e;
    } finally {
        syncingInstances.delete(profileId);
        if (getInstanceState(profileId).phase === 'syncing') setPhase(profileId, 'idle');
    }
}

export async function getRecommendedJava(mcVersion) {
    if (!mcVersion) return 17;
    return invoke('recommended_java', { mcVersion });
}

export async function prepararCliente(profileId, profile, { force = false, isLocal = false } = {}) {
    checkCancelled(profileId);
    const baseDir = await getBaseDirectory();
    const instanceDir = isLocal
        ? await invoke('get_minecraft_default_path')
        : await getInstanceDir(profileId);
    const installersDir = `${baseDir}/installers`;
    const targetVersionId = profile.version_id || profile.mc_version;

    if (force) {
        updateStatus("Limpiando instalación anterior...");
        updateCardProgress(profileId, 2, 'Limpiando archivos previos...');
        await resetInstanceLibraries(profileId);
    }
    checkCancelled(profileId);

    await invoke('ensure_dir', { path: instanceDir });
    await invoke('ensure_dir', { path: installersDir });
    await invoke('ensure_launcher_profile', { instanceDir });
    checkCancelled(profileId);
    await invoke('ensure_vanilla_version', { instanceDir, mcVersion: profile.mc_version });
    checkCancelled(profileId);

    const autoJava = !profile.java_version || profile.java_auto === true;
    const resolveJava = versionId => invoke('installed_java_major', {instanceDir, versionId, mcVersion: profile.mc_version});
    const major = autoJava ? await resolveJava(targetVersionId) : profile.java_version;
    async function runtime(version) {
        updateCardProgress(profileId, 15, 'Comprobando Java ' + version + '…');
        try {
            return await invoke('verify_and_get_java', { version, baseDir });
        } catch {
            checkCancelled(profileId);
            updateCardProgress(profileId, 25, 'Descargando Java ' + version + '…');
            await invoke('download_java_command', { version, baseDir });
            return invoke('verify_and_get_java', { version, baseDir });
        }
    }
    let javaPath = await runtime(major);
    checkCancelled(profileId);

    let isInstalled = false;
    try {
        isInstalled = await invoke('check_version_installed', { instanceDir, versionId: targetVersionId });
    } catch (e) {
        console.warn("No se pudo comprobar la versión", e);
    }

    if (profile.loader_name === 'Fabric') {
        if (!isInstalled || force) {
            updateStatus(`Preparando Fabric...`);
            updateCardProgress(profileId, 40, 'Preparando Fabric...');
            await invoke('ensure_fabric_profile', {
                instanceDir, mcVersion: profile.mc_version, loaderVersion: profile.loader_version
            });
        } else {
            updateStatus(`Fabric ya estaba instalado.`);
            updateCardProgress(profileId, 40, `Verificado Fabric`);
        }
    } else if (profile.loader_url) {
        if (!isInstalled || force) {
            updateStatus(`Preparando ${profile.loader_name}...`);
            updateCardProgress(profileId, 40, `Instalando ${profile.loader_name}...`);
            const installerPath = `${installersDir}/${profile.loader_name.toLowerCase()}-${profile.mc_version}-installer.jar`;
            await invoke('download_generic_file', { url: profile.loader_url, destPath: installerPath });
            checkCancelled(profileId);
            await invoke('execute_jar', {
                javaPath, jarPath: installerPath,
                args: ["--installClient", instanceDir], workDir: installersDir
            });

            checkCancelled(profileId);
            const detectedId = await invoke('detect_installed_loader_version', {
                instanceDir, mcVersion: profile.mc_version
            });
            if (detectedId && detectedId !== profile.version_id) {
                profile.version_id = detectedId;
                await saveProfileToDisk(profileId, profile);
            }
        } else {
            updateStatus(`${profile.loader_name} ya estaba instalado.`);
            updateCardProgress(profileId, 40, `Verificado ${profile.loader_name}`);
        }
    }
    checkCancelled(profileId);

    const finalVersionId = profile.version_id || profile.mc_version;

    if (autoJava) {
        const resolved = await resolveJava(finalVersionId);
        if (resolved !== major) javaPath = await runtime(resolved);
        profile.java_auto = true;
        profile.java_version = resolved;
    }
    return { javaPath, instanceDir, targetVersionId: finalVersionId, wasAlreadyInstalled: isInstalled };
}

export async function iniciarJuego(profileId, force = false, isLocal = false, localProfileData = null, { server = null } = {}) {
    const profile = isLocal ? localProfileData : getProfiles()[profileId];
    if (!profileId || !profile) return;
    launchArgs.set(profileId, { isLocal, localProfileData, server });

    if (!getAuthSession()) {
        updateStatus("Iniciá sesión antes de jugar");
        document.dispatchEvent(new CustomEvent('lumineria:require-login'));
        return;
    }
    let session = getAuthSession();
    if (sessionNeedsRefresh()) {
        updateStatus("Renovando la sesión de Microsoft...");
        try {
            session = await ensureFreshSession();
        } catch (e) {
            updateStatus(`No se pudo renovar la sesión. ${e.message || e}`);
            if (getAuthSession() === session && !session.temporary && session.refreshToken) {
                const retry = await showConfirm('Podés volver a pulsar Jugar para reintentar sin perder la cuenta. ¿Querés iniciar sesión de nuevo ahora?', 'Microsoft');
                if (!retry || getAuthSession() !== session) return;
            }
            if (getAuthSession() === session) document.dispatchEvent(new CustomEvent('lumineria:renew-login'));
            return;
        }
    }

    cancelRequested.delete(profileId);
    setPhase(profileId, 'preparing');
    setInstancePreparing(profileId, true);
    updateCardProgress(profileId, 5, 'Preparando...');

    try {
        const bridge = !isLocal && profile.is_official && profile.bridge;
        let enabled = bridge && bridge.mode === 'required';
        if (enabled) {
            updateCardProgress(profileId, 5, 'Verificando puente de eventos...');
            await invoke('prepare_bridge', { id: profileId, enabled, preflight: true });
        }
        if (bridge?.mode === 'optional') {
            enabled = await showConfirm('¿Usar el puente de eventos en esta partida? Puede aportar datos de juego a Discord según tu privacidad.', 'Puente de eventos');
        }
        checkCancelled(profileId);
        const { javaPath, instanceDir, targetVersionId } = await prepararCliente(profileId, profile, { force, isLocal });

        if (profile.packwiz_url && !profile.last_checked_at) {
            updateCardProgress(profileId, 60, 'Descargando mods por primera vez...');
            try {
                await sincronizarModpack(profileId, { silent: true });
                profile.last_checked_at = Date.now();
                await saveProfileToDisk(profileId, profile);
            } catch (e) {
                console.warn('No se pudo sincronizar mods, se continúa con los ya instalados:', e);
                updateStatus('Sin conexión al servidor de mods — iniciando con lo que ya está instalado.');
            }
        }
        checkCancelled(profileId);

        if (bridge) {
            try {
                await invoke('prepare_bridge', { id: profileId, enabled, preflight: false });
            } catch (error) {
                if (!enabled || bridge.mode !== 'optional' || !await showConfirm(String(error) + ' ¿Continuar sin el puente gestionado?', 'Puente de eventos')) throw error;
                await invoke('prepare_bridge', { id: profileId, enabled: false, preflight: false });
            }
            checkCancelled(profileId);
        }

        // Solo instancias propias: lo que pidan los jars de mods/ (también los puestos a mano).
        if (!isLocal && !profile.is_official) {
            updateCardProgress(profileId, 75, 'Revisando dependencias de los mods...');
            await revisarDependencias({ profileId, instanceDir, mcVersion: profile.mc_version, loaderName: profile.loader_name });
            checkCancelled(profileId);
        }

        updateStatus("Descargando assets y lanzando el juego...");
        updateCardProgress(profileId, 85, 'Descargando assets...');

        const unlisten = await listen('assets-progress', (event) => {
            const { done, total } = event.payload;
            const pct = 85 + Math.floor((done / total) * 14);
            updateCardProgress(profileId, pct, `Descargando assets (${done}/${total})...`);
        });

        try {
            setPhase(profileId, 'running');
            await invoke('launch_minecraft', {
                options: {
                    profileId, title: profile.title, loaderName: profile.loader_name,
                    presence: localStorage.getItem("lum.presence." + profileId) || "detailed",
                    queryServer: localStorage.getItem("lum.queryServer." + profileId) !== "false",
                    shareServer: localStorage.getItem("lum.shareServer." + profileId) !== "false",
                    instanceDir, versionId: targetVersionId, javaPath,
                    ramMinMb: getSettings().ramMinMb, ramMaxMb: getSettings().ramMaxMb,
                    extraJavaArgs: getSettings().javaArgsExtra || "",
                    mcVersion: profile.mc_version,
                    server
                },
                auth: session
            });
        } finally {
            unlisten();
        }

        updateCardProgress(profileId, 100, '¡Listo!');
        updateStatus("¡Disfruta tu aventura!");
        refreshCardStatus(profileId);

    } catch (e) {
        if (e?.isCancelled || e?.kind === 'cancelled') {
            updateStatus("Descarga cancelada.");
            updateCardProgress(profileId, 0, '');
            setPhase(profileId, 'idle');
            refreshCardStatus(profileId);
        } else {
            updateStatus(`Error: ${e}`);
            updateCardProgress(profileId, 0, '');
            console.error(e);
            setPhase(profileId, 'idle');
            refreshCardStatus(profileId);
        }
    } finally {
        if (isPreparing(profileId)) setPhase(profileId, 'idle');
        setInstancePreparing(profileId, false);
    }
}

export async function abrirCarpetaInstancia(profileId) {
    if (!profileId) return;
    const instanceDir = await getInstanceDir(profileId);
    await invoke('ensure_dir', { path: instanceDir });
    await invoke('open_folder', { path: instanceDir });
}
