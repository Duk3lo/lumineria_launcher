// Aplica la marca de un estudio a la página del launcher. La usan el launcher y la
// vista previa del manager, así que no importa nada y recibe el documento.
// Los campos vacíos devuelven el aspecto original.
export function applyBrand(doc, studio) {
    const byId = (id) => doc.getElementById(id);
    const image = (src, className) => {
        const img = doc.createElement('img');
        img.className = className;
        img.alt = '';
        img.src = src;
        return img;
    };

    doc.title = studio.name;
    doc.querySelector('.app-header .logo').textContent = studio.name;
    byId('studio-name').textContent = studio.name;
    byId('studio-tagline').textContent = studio.tagline || '';
    byId('mods-published-note').textContent =
        `Instancia publicada: la gestiona ${studio.name} y no admite mods extra.`;

    byId('studio-logo').replaceChildren(...(studio.logo ? [image(studio.logo, 'studio-logo-img')] : []));
    // Con logo propio, el cristal de fondo sobra.
    doc.querySelector('.main-crystal-overlay').classList.toggle('hidden', Boolean(studio.logo));

    const root = doc.documentElement.style;
    const set = (name, value) => (value ? root.setProperty(name, value) : root.removeProperty(name));
    set('--bg-dark', studio.background);
    set('--brand-violet', studio.accent);
    set('--brand-pink', studio.accent && `color-mix(in srgb, ${studio.accent} 60%, black)`);
    set('--primary-glow', studio.accent && `color-mix(in srgb, ${studio.accent} 65%, white)`);

    const view = byId('view-play');
    // `new URL` escapa comillas y espacios antes de meterlo en `url()`.
    view.style.backgroundImage = studio.cover
        ? `linear-gradient(rgba(0,0,0,.45), rgba(0,0,0,.65)), url("${new URL(studio.cover).href}")`
        : '';
    view.classList.toggle('has-cover', Boolean(studio.cover));
}
