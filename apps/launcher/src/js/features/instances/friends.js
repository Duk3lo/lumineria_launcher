import { invoke, openExternal } from '../../core/tauri.js';
import { getInstanceDir } from '../../core/state.js';
import { showAlert, showConfirm } from '../../ui/dialogs.js';
import { isRunning } from '../../core/instanceState.js';

const methods = {
    mixed: ['Para jugar con cuentas Microsoft y locales, usá un servidor propio en una red privada. Instalá LumineriaMod compatible en el servidor y el puente en los clientes que deban verificarse con Microsoft. Las cuentas locales necesitan registro. Verificá la autenticación antes de invitar al grupo.'],
    lan: ['En el mundo, pulsá Esc → Abrir en LAN y anotá el puerto indicado. Tus amigos pueden entrar desde Multijugador → Conexión directa con la IP local del anfitrión y ese puerto. En un servidor dedicado usá su puerto configurado.'],
    tailscale: ['Para un grupo de hasta 6 usuarios en el plan personal, instalá Tailscale en cada equipo. Invitá a los jugadores a la misma red. Usá la IP de Tailscale del anfitrión y el puerto de Minecraft en Conexión directa. Al terminar, cerrá el mundo o detené el servidor.', 'https://tailscale.com/kb/1017/install'],
    zerotier: ['El plan personal admite 10 dispositivos. Creá una red privada, compartí su ID con tus amigos y autorizá sus dispositivos. Conectate a la IP administrada del anfitrión y al puerto de Minecraft. Retirá el acceso cuando termine la partida.', 'https://docs.zerotier.com/quickstart/'],
    e4mc: ['El anfitrión instala el mod compatible y abre su mundo en LAN. Compartí la dirección temporal solo con tus invitados. Cerrá el mundo para terminar. El túnel es público y se conservan los requisitos de autenticación.', 'https://modrinth.com/mod/e4mc'],
    essential: ['Requiere autenticación oficial. Con versiones compatibles, agregá a tus amigos en Essential y usá la opción de alojar un mundo e invitarlos. Cerrá el mundo para terminar.', 'https://essential.gg/en/wiki/start-hosting'],
};

let revision = 0;
export function configureFriends(id, profile, local) {
    const current = ++revision;
    const mode = document.getElementById('friends-mode');
    const link = document.getElementById('friends-link');
    const mod = document.getElementById('friends-mod');
    const help = document.getElementById('friends-help');
    mode.onchange = () => {
        const [message, url] = methods[mode.value];
        help.textContent = message;
        link.classList.toggle('hidden', !url);
        link.onclick = () => openExternal(url).catch(e => showAlert(String(e)));
        const supported = !local && !profile.is_official && /^(fabric|forge|neoforge|quilt)$/i.test(profile.loader_name);
        const needsMod = ['essential','e4mc'].includes(mode.value);
        mod.classList.toggle('hidden', !needsMod || !supported);
        if (needsMod && !supported) help.textContent += ' Para instalarlo necesitás una instancia propia con un cargador compatible.';
        mod.disabled = false;
        mod.textContent = 'Buscar versión compatible';
    };
    mode.onchange();
    mod.onclick = async () => {
        const slug = mode.value;
        const active = () => current === revision && mode.value === slug;
        if (isRunning(id)) return showAlert('Cerrá la partida antes de instalar mods.');
        mod.disabled = true;
        mod.textContent = 'Comprobando compatibilidad…';
        try {
            const target = { mcVersion: profile.mc_version, loaderName: profile.loader_name };
            const result = await invoke('modrinth_search', { query: slug, sort: 'downloads', offset: 0, ...target });
            if (!active()) return;
            const hit = result.hits.find(item => item.slug === slug);
            if (!hit) return showAlert('No encontré una versión compatible para esta instancia.');
            if (!await showConfirm(`¿Instalar ${hit.title} para ${profile.loader_name} ${profile.mc_version} en ${profile.title}?`, 'Jugar juntos')) return;
            if (!active() || isRunning(id)) return;
            await invoke('install_user_mod', { profileId: id, instanceDir: await getInstanceDir(id), ...target, projectId: hit.project_id, title: hit.title, iconUrl: hit.icon_url || null });
            if (active()) help.textContent = hit.title + ' instalado. ' + methods[slug][0];
        } catch (error) {
            if (active()) await showAlert(String(error));
        } finally {
            if (active()) { mod.disabled = false; mod.textContent = 'Buscar versión compatible'; }
        }
    };
}
