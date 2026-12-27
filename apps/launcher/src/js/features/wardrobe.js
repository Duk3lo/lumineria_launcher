import { accountId, ensureFreshSession, getAuthSession, sessionNeedsRefresh, sessionStore } from '../core/state.js';
import { invoke } from '../core/tauri.js';

const el = id => document.getElementById('ward-' + id);
const status = text => { el('status').textContent = String(text); };

function face(skin) {
    const canvas = document.createElement('canvas');
    canvas.width = canvas.height = 8;
    const ctx = canvas.getContext('2d');
    for (const x of [8, 40]) ctx.drawImage(skin, x, 8, 8, 8, 0, 0, 8, 8);
    return canvas;
}

// Última skin vista de cada cuenta: se muestra al abrir mientras se consulta Minecraft.
const portraits = new Map();
const portraitKey = id => 'lumineria.portrait.' + id;

/** Cara de la cuenta si ya se conoce su skin; si no, `null`. */
export function accountFace(id) {
    return portraits.has(id) ? face(portraits.get(id).image) : null;
}

async function savedPortrait(id) {
    if (portraits.has(id)) return portraits.get(id);
    try {
        const saved = JSON.parse(localStorage.getItem(portraitKey(id)));
        if (!saved?.src?.startsWith('data:image/png;base64,')) return null;
        const found = { image: await decode(saved.src), model: saved.model === 'slim' ? 'slim' : 'classic' };
        if (!portraits.has(id)) portraits.set(id, found);
        return portraits.get(id);
    } catch { return null; }
}

function flat(skin, slim) {
    const ctx = el('flat').getContext('2d');
    ctx.clearRect(0, 0, 16, 32);
    ctx.drawImage(face(skin), 4, 0);
    const modern = skin.height === 64;
    const arm = slim ? 3 : 4;
    for (const [u,v,x,y,w] of [[20,20,4,8,8],[44,20,4-arm,8,arm],[modern?36:44,modern?52:20,12,8,arm],
        [4,20,4,20,4],[modern?20:4,modern?52:20,8,20,4]]) {
        ctx.drawImage(skin,u,v,w,12,x,y,w,12);
    }
}

async function decode(source) {
    const image = new Image();
    image.src = source;
    await image.decode();
    if (image.width !== 64 || ![32,64].includes(image.height)) throw Error('Usá un PNG de 64 × 64 o 64 × 32.');
    return image;
}

async function texture(url, name) {
    const bytes = await (name === undefined ? invoke('texture_png', { url }) : invoke('ely_texture', {name}));
    const reader = new FileReader();
    const ready = new Promise((resolve, reject) => {
        reader.onload = () => resolve(reader.result);
        reader.onerror = () => reject(reader.error);
    });
    reader.readAsDataURL(new Blob([new Uint8Array(bytes)], {type:'image/png'}));
    return decode(await ready);
}

function sample() {
    const canvas = document.createElement('canvas');
    canvas.width = canvas.height = 64;
    const ctx = canvas.getContext('2d');
    for (const [color, x,y,w,h] of [
        ['#dc976a',0,0,32,16],['#261638',0,0,32,10],['#241830',9,12,2,1],['#241830',13,12,2,1],
        ['#8242e2',16,16,40,16],['#f28dc7',22,23,4,3],['#8242e2',32,48,16,16],
        ['#dc976a',40,28,16,4],['#dc976a',32,60,16,4],['#28254a',0,16,16,16],['#28254a',16,48,16,16],
        ['#e3dfff',0,30,16,2],['#e3dfff',16,62,16,2]
    ]) { ctx.fillStyle=color; ctx.fillRect(x,y,w,h); }
    return canvas;
}

export function capeThumbnail(image) {
    const canvas = document.createElement('canvas');
    canvas.width = 10;
    canvas.height = 16;
    // Cara exterior de la capa en el atlas de Minecraft.
    canvas.getContext('2d').drawImage(image, 1, 1, 10, 16, 0, 0, 10, 16);
    return canvas;
}

export function initWardrobe() {
    const theme = el('theme');
    theme.value = localStorage.getItem('lum.theme') || 'original';
    document.documentElement.dataset.theme = theme.value;
    theme.onchange = () => {
        document.documentElement.dataset.theme = theme.value;
        localStorage.setItem('lum.theme',theme.value);
    };
    const home = document.getElementById('home-character');
    home.onclick = () => document.getElementById('wardrobe-open').click();
    function remember(id, image, model) {
        portraits.set(id, { image, model });
        try { localStorage.setItem(portraitKey(id), JSON.stringify({ src: image.src, model })); }
        catch { /* sin espacio: solo se pierde la copia para el próximo inicio */ }
        portrait(image, model);
    }
    function portrait(image,model) {
        document.getElementById('account-avatar').replaceChildren(face(image));
        const canvas = home.querySelector('canvas');
        const ctx = canvas.getContext('2d');
        ctx.clearRect(0,0,180,252);
        if (window.skinview3d) {
            let player;
            try {
                player = new window.skinview3d.SkinViewer({width:180,height:252,renderPaused:true});
                player.loadSkin(image, { model: model === 'slim' ? 'slim' : 'default' });
                player.playerObject.rotation.y = -0.38;
                player.render();
                ctx.drawImage(player.canvas,0,0,180,252);
                home.hidden = false;
            } catch { home.hidden = true; }
            finally { player?.dispose(); }
        }
    }
    let homeRequest = 0;
    async function showHome(session) {
        const n = ++homeRequest;
        const id = accountId(session);
        if (session?.userType !== 'msa' || session.temporary) { home.hidden = true; return; }
        const saved = await savedPortrait(id);
        if (n !== homeRequest) return;
        if (saved) portrait(saved.image, saved.model);
        else home.hidden = true;
        if (dialog.open) return;
        try {
            // Renovar la sesión avisa a sessionStore y vuelve a entrar aquí con la nueva.
            if (sessionNeedsRefresh(session)) await ensureFreshSession();
            if (n !== homeRequest) return;
            const data = await invoke('minecraft_appearance',{account:id,change:{action:'read'}});
            const current = data.skins.find(s => s.state === 'ACTIVE');
            if (!current || n !== homeRequest) return;
            const image = await texture(current.url);
            if (n === homeRequest) remember(id, image, current.variant.toLowerCase());
        } catch (error) { console.warn('No se pudo cargar la skin:', error); }
    }
    sessionStore.subscribe(showHome);
    const textures = new Map();
    let back = false;
    function turn(rear) {
        back = rear;
        if (!viewer) return;
        viewer.autoRotate = false;
        viewer.resetCameraPose();
        viewer.playerObject.rotation.y = back ? Math.PI : -0.32;
        viewer.zoom = Number(el('zoom').value);
        el('spin').textContent = 'Girar';
        el('back').textContent = back ? 'Ver frente' : 'Ver espalda';
    }
    function capeTexture(entry) {
        if (!textures.has(entry.id)) textures.set(entry.id, texture(entry.url));
        return textures.get(entry.id);
    }
    function collection() {
        const n = generation;
        el('collection').replaceChildren();
        for (const entry of capes) {
            const button = document.createElement('button');
            button.dataset.id = entry.id;
            button.textContent = entry.alias || 'Capa';
            button.title = entry.state === 'ACTIVE' ? 'Equipada en Minecraft' : 'Probar capa';
            button.onclick = () => {
                el('capes').value = entry.id;
                turn(true);
                cape().catch(status);
            };
            el('collection').append(button);
            capeTexture(entry).then(image => {
                if (live(n)) button.prepend(capeThumbnail(image));
            }).catch(() => { button.title = 'No se pudo cargar la textura'; });
        }
    }
    const dialog = document.getElementById('wardrobe');
    let viewer, skin, original, account, wardrobe, capes, busy, generation = 0;
    const key = () => 'lumineria.skins.' + account;
    const live = n => dialog.open && n === generation && accountId(getAuthSession()) === account;
    function controls() {
        const online = getAuthSession()?.userType === 'msa' && !!original;
        for (const id of ['apply','reset','cape']) el(id).disabled = busy || !online;
        el('apply').disabled ||= !(skin instanceof Image);
        el('original').disabled = !original;
        el('save').disabled = !(skin instanceof Image);
        el('import').disabled = busy;
    }
    function preview(image, model = el('model').value) {
        skin = image;
        el('model').value = model;
        flat(image, model === 'slim');
        viewer?.loadSkin(image, { model: model === 'slim' ? 'slim' : 'default' });
        controls();
    }
    async function cape() {
        const n = generation;
        const selected = capes.find(c => c.id === el('capes').value);
        for (const button of el('collection').children) {
            button.setAttribute('aria-pressed', String(button.dataset.id === selected?.id));
        }
        viewer?.loadCape(null);
        if (!selected || !viewer) return;
        const image = await capeTexture(selected);
        if (live(n) && el('capes').value === selected.id) viewer.loadCape(image, { backEquipment: el('wings').checked ? 'elytra' : 'cape' });
    }
    async function profile(change) {
        const n = generation;
        busy = true;
        controls();
        status('Consultando Minecraft…');
        try {
            await ensureFreshSession();
            if (!live(n)) return;
            const result = await invoke('minecraft_appearance', { account, change });
            if (!live(n)) return;
            const current = result.skins.find(s => s.state === 'ACTIVE') ?? result.skins[0];
            capes = result.capes;
            el('capes').replaceChildren(new Option('Sin capa',''), ...capes.map(c => new Option(c.alias, c.id)));
            el('capes').value = capes.find(c => c.state === 'ACTIVE')?.id || '';
            const image = current ? await texture(current.url) : sample();
            if (!live(n)) return;
            original = [image, current?.variant === 'SLIM' ? 'slim' : 'classic'];
            preview(...original);
            if (current) remember(account, ...original);
            collection();
            await cape();
            if (live(n)) status(change.action === 'read' ? 'Perfil de Minecraft · Java Edition' : 'Perfil actualizado.');
        } catch (error) { if (live(n)) status(error); }
        finally { if (live(n)) { busy = false; controls(); } }
    }
    function gallery() {
        const n = generation;
        el('gallery').replaceChildren();
        for (const entry of wardrobe) {
            const row = document.createElement('div');
            const choose = document.createElement('button');
            choose.className = 'secondary-btn';
            choose.textContent = 'Skin';
            choose.title = 'Probar skin';
            decode(entry.src).then(image => {
                choose.replaceChildren(face(image));
                choose.onclick = () => preview(image,entry.model);
            }).catch(() => { if (live(n)) status('Hay una skin dañada en el armario.'); });
            const remove = document.createElement('button');
            remove.textContent = '×';
            remove.className = 'secondary-btn';
            remove.title = 'Quitar del armario';
            remove.onclick = () => save(wardrobe.filter(s => s !== entry));
            row.append(choose,remove);
            el('gallery').append(row);
        }
    }
    function save(entries) {
        try { localStorage.setItem(key(),JSON.stringify(entries)); wardrobe = entries; gallery(); }
        catch { status('El armario está lleno. Quitá una skin antes de guardar.'); }
    }
    function open() {
        document.getElementById('accounts-modal').classList.add('hidden');
        account = accountId(getAuthSession());
        original = null;
        capes = [];
        textures.clear();
        el('collection').replaceChildren();
        back = false;
        el('back').textContent = 'Ver espalda';
        busy = false;
        dialog.showModal();
        el('name').textContent = getAuthSession()?.username || 'Vista previa';
        el('capes').replaceChildren(new Option('Sin capa',''));
        el('motion').value = '';
        el('zoom').value = '1';
        el('wings').checked = false;
        el('spin').textContent = 'Girar';
        status('Vista previa local. Entrá con Microsoft para cambiar tu skin oficial.');
        try {
            viewer = new window.skinview3d.SkinViewer({canvas:el('3d'), width:310, height:340});
            viewer.playerObject.rotation.y = -0.32;
        } catch { viewer = null; }
        el('flat').hidden = !!viewer;
        el('3d').hidden = !viewer;
        for (const id of ['motion','zoom','spin','wings','back']) el(id).disabled = !viewer;
        preview(sample(),'classic');
        try {
            wardrobe = JSON.parse(localStorage.getItem(key()) || '[]').filter(s => s?.src?.startsWith('data:image/png;base64,') && ['classic','slim'].includes(s.model));
        } catch { wardrobe = []; status('No se pudo leer el armario local.'); }
        gallery();
        if (getAuthSession()?.userType === 'msa') void profile({action:'read'});
    }
    dialog.onclose = () => { generation++; viewer?.dispose(); viewer = null; };
    sessionStore.subscribe(session => { if (dialog.open && accountId(session) !== account) dialog.close(); });
    document.getElementById('wardrobe-open').onclick = document.getElementById('wardrobe-account').onclick = open;
    if (getAuthSession()) void showHome(getAuthSession());
    el('import').onclick = () => el('file').click();
    el('file').onchange = async event => {
        const file = event.target.files[0];
        event.target.value = '';
        if (!file) return;
        if (file.size > 524288 || file.type !== 'image/png') return status('Elegí un PNG de hasta 512 KB.');
        const n = generation;
        try {
            const bytes = new Uint8Array(await file.arrayBuffer());
            const image = await decode('data:image/png;base64,' + btoa(Array.from(bytes,b => String.fromCharCode(b)).join('')));
            if (live(n)) { preview(image); status('Vista previa. Todavía no cambiaste tu perfil.'); }
        } catch { if (live(n)) status('Usá una skin PNG válida de 64 × 64 o 64 × 32.'); }
    };
    el('model').onchange = () => preview(skin);
    el('save').onclick = () => save([{src:skin.src,model:el('model').value}, ...wardrobe.filter(s => s.src !== skin.src)]);
    el('original').onclick = () => preview(...original);
    el('spin').onclick = () => { viewer.autoRotate = !viewer.autoRotate; el('spin').textContent = viewer.autoRotate ? 'Detener' : 'Girar'; };
    el('motion').onchange = e => { viewer.animation = e.target.value ? new window.skinview3d[e.target.value]() : null; };
    el('zoom').oninput = e => { viewer.zoom = Number(e.target.value); };
    el('back').onclick = () => turn(!back);
    el('capes').onchange = el('wings').onchange = () => { turn(true); cape().catch(status); };
    el('find').onclick = async () => {
        const n = generation;
        try {
            const image = await texture(null,el('nick').value.trim());
            if (live(n)) { preview(image); turn(false); status('Vista previa de Ely.by. Tu skin oficial sigue igual.'); }
        } catch (error) { if (live(n)) status(error); }
    };
    el('ely').onclick = () => invoke('ely_skins').catch(status);
    for (const [id,label] of [['apply','aplicar esta skin'],['reset','restablecer la skin'],['cape','cambiar la capa']]) {
        el(id).onclick = () => {
            if (!window.confirm('¿Querés ' + label + ' en tu cuenta de Minecraft?')) return;
            if (id === 'apply') return profile({action:'skin',variant:el('model').value,png:Array.from(atob(skin.src.split(',')[1]),c=>c.charCodeAt(0))});
            return profile(id === 'cape' ? {action:'cape',id:el('capes').value} : {action:'reset'});
        };
    }
}
