import { initWardrobe } from "../features/wardrobe.js";
import { fetchProfiles, syncInstalledProfilesFromDatabase } from './state.js';
import { updater, tauriProcess, invoke } from './tauri.js';
import { drawProfiles, updateStatus, initSettingsPanel, initInstanceEventListeners } from '../ui/ui.js';
import { initDialogs } from '../ui/dialogs.js';
import { initConsole } from '../ui/console.js';
import { iniciarJuego, abrirCarpetaInstancia, requestCancelPreparation, initRenameRequests } from '../features/instances/launcher.js';
import { initInstanceDetail, openInstanceDetail } from '../features/instances/instanceDetail.js';
import { initCreator } from '../features/instances/creator.js';
import { closeLoginModal, handleOfflineLogin, handleMicrosoftLogin, handleMicrosoftLoginCancel, initAuth, initLoginProgress, handleAccountButton, closeAccountsModal, handleAddAccount } from '../features/auth/auth.js';
import { loadExploreModpacks, initExplore } from '../features/explore/explore.js';
import { initPlayNow, showPlayNow } from '../features/play/playNow.js';
import { initStudio } from '../features/play/studio.js';
import { initCloseGuard } from '../ui/closeGuard.js';

async function checkForUpdates() {
    try {
        const { check } = updater;
        const { relaunch } = tauriProcess;
        const update = await check();
        if (update) {
            updateStatus(`Actualización ${update.version} disponible...`);
            await update.downloadAndInstall();
            await relaunch();
        }
    } catch (e) {
        console.warn('No se pudo comprobar actualizaciones:', e);
    }
}

// Marca el destino activo de la barra inferior: clase para el estilo y
// aria-current="page" en el botón para la accesibilidad.
function setActiveDestination(item) {
    document.querySelectorAll('.game-list li').forEach(li => {
        li.classList.remove('active');
        li.querySelector('.nav-item')?.removeAttribute('aria-current');
    });
    item.classList.add('active');
    item.querySelector('.nav-item')?.setAttribute('aria-current', 'page');
}

function withTimeout(promise, ms) {
    return Promise.race([
        promise,
        new Promise((_, reject) => setTimeout(() => reject(new Error('Tiempo de espera agotado')), ms))
    ]);
}

document.addEventListener('DOMContentLoaded', async () => {
    try {
        updateStatus("Cargando instancias locales...");
        initInstanceDetail();
        initCreator();
        initExplore();
        initPlayNow();
        initStudio();
        initInstanceEventListeners();
        initCloseGuard();
        let profilesReady = false;
        void initSettingsPanel().catch(() => updateStatus('No se pudieron leer los ajustes.'));
        async function loadInstances() {
            try {
                await withTimeout(fetchProfiles(), 8000);
                profilesReady = true;
                drawProfiles('custom');
                updateStatus('Instancias cargadas.');
                if (!viewPlay.classList.contains('hidden')) showPlayNow();
                await withTimeout(syncInstalledProfilesFromDatabase(), 8000);
                drawProfiles();
            } catch {
                updateStatus(profilesReady ? 'Catálogo remoto no disponible. Usando datos locales.'
                    : 'No se pudieron cargar las instancias. Volvé a pulsar Instancias.');
            }
        }
        initDialogs();
        initWardrobe();
        initRenameRequests();
        initConsole();

        const viewPlay = document.getElementById('view-play');
        const viewGrid = document.getElementById('view-grid');
        const viewExplore = document.getElementById('view-explore');
        const viewInstance = document.getElementById('view-instance');
        const gameTitle = document.getElementById('game-title');
        const gameSubtitle = document.getElementById('game-subtitle');

        document.getElementById('login-microsoft-btn')?.addEventListener('click', handleMicrosoftLogin);
        document.getElementById('login-microsoft-cancel-btn')?.addEventListener('click', handleMicrosoftLoginCancel);

        document.getElementById('btn-play-now').addEventListener('click', (e) => {
            setActiveDestination(e.currentTarget);

            viewGrid.classList.add('hidden');
            viewExplore.classList.add('hidden');
            viewInstance.classList.add('hidden');
            viewPlay.classList.remove('hidden');
            showPlayNow();
        });

        document.getElementById('btn-my-instances').addEventListener('click', (e) => {
            setActiveDestination(e.currentTarget);

            viewPlay.classList.add('hidden');
            viewExplore.classList.add('hidden');
            viewInstance.classList.add('hidden');
            viewGrid.classList.remove('hidden');

            if (gameTitle) gameTitle.innerText = 'Tus Instancias';
            if (gameSubtitle) gameSubtitle.innerText = 'Selecciona una instancia y prepárate para la aventura.';

            if (profilesReady) drawProfiles('custom');
            else void loadInstances();
        });

        document.getElementById('btn-local-instances')?.addEventListener('click', (e) => {
            setActiveDestination(e.currentTarget);

            viewPlay.classList.add('hidden');
            viewExplore.classList.add('hidden');
            viewInstance.classList.add('hidden');
            viewGrid.classList.remove('hidden');

            if (gameTitle) gameTitle.innerText = 'Instancias Locales';
            if (gameSubtitle) gameSubtitle.innerText = 'Instancias detectadas en tu carpeta .minecraft original.';

            drawProfiles('local');
        });

        document.getElementById('btn-explore-modpacks').addEventListener('click', (e) => {
            setActiveDestination(e.currentTarget);

            viewPlay.classList.add('hidden');
            viewGrid.classList.add('hidden');
            viewInstance.classList.add('hidden');
            viewExplore.classList.remove('hidden');
            loadExploreModpacks();
        });

        document.addEventListener('lumineria:play-profile', (e) => iniciarJuego(e.detail.id, e.detail.force, e.detail.isLocal, e.detail.localProfile));
        document.addEventListener('lumineria:open-folder', (e) => abrirCarpetaInstancia(e.detail.id));
        document.addEventListener('lumineria:open-instance-detail', (e) => openInstanceDetail(e.detail.id, e.detail.isLocal, e.detail.localProfile));
        document.addEventListener('lumineria:open-mods', (e) => {
            openInstanceDetail(e.detail.id);
            document.querySelector('.tab-btn[data-tab="tab-mods"]')?.click();
        });
        document.addEventListener('lumineria:cancel-preparation', async (e) => {
            requestCancelPreparation(e.detail.id);
            try {
                await invoke('cancel_preparation', { profileId: e.detail.id });
            } catch (err) {
                console.warn('No se pudo cancelar en el backend:', err);
            }
        });
        document.getElementById('login-btn')?.addEventListener('click', handleAccountButton);
        document.getElementById('accounts-modal-close')?.addEventListener('click', closeAccountsModal);
        document.getElementById('account-add-btn')?.addEventListener('click', handleAddAccount);
        document.getElementById('login-modal-close')?.addEventListener('click', closeLoginModal);
        document.getElementById('login-offline-btn')?.addEventListener('click', () => {
            const username = document.getElementById('login-username-input')?.value || '';
            handleOfflineLogin(username);
        });

        showPlayNow();
        void initAuth();
        initLoginProgress();
        void loadInstances();
        checkForUpdates();

    } catch (error) {
        updateStatus("Error al cargar el launcher");
        console.error("Error en main.js:", error);
    }
});

window.addEventListener('blur', () => document.body.classList.add('sin-foco'));
window.addEventListener('focus', () => document.body.classList.remove('sin-foco'));
