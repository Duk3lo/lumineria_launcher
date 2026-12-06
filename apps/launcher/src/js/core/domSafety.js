export function setSafeBackgroundImage(el, url, fallback = 'assets/logo.png') {
    try {
        const parsed = new URL(url, window.location.href);
        if (!['http:', 'https:', 'asset:', 'file:'].includes(parsed.protocol)) {
            throw new Error('esquema no permitido');
        }
        el.style.backgroundImage = `url("${CSS.escape(parsed.href)}")`;
    } catch {
        el.style.backgroundImage = `url("${fallback}")`;
    }
}
/**
 * Crea un elemento asignando el texto con textContent (nunca se interpreta como HTML).
 * `props.className`, `props.text` y `props.attrs` son opcionales.
 */
export function createEl(tag, { className, text, attrs } = {}, children = []) {
    const el = document.createElement(tag);
    if (className) el.className = className;
    if (text !== undefined && text !== null) el.textContent = String(text);
    if (attrs) {
        for (const [name, value] of Object.entries(attrs)) {
            if (value === false || value === null || value === undefined) continue;
            el.setAttribute(name, value === true ? '' : String(value));
        }
    }
    for (const child of children) {
        if (child) el.appendChild(child);
    }
    return el;
}

/** Sustituye el contenido de `container` por un único mensaje de texto plano. */
export function setMessage(container, className, message) {
    container.replaceChildren(createEl('p', { className, text: message }));
}

const LOGO_FULL = 'assets/logo.png';
const LOGO_CARD = 'assets/logo-card.png';

/**
 * Imagen de tarjeta: <img> perezoso y asíncrono con esquema validado y
 * fallback ligero si falla. El logo local se sustituye por una miniatura.
 */
export function createSafeImage(url, { className = '', fallback = LOGO_CARD } = {}) {
    const img = document.createElement('img');
    img.className = className;
    img.alt = '';
    img.loading = 'lazy';
    img.decoding = 'async';
    img.draggable = false;
    let src = fallback;
    try {
        const parsed = new URL(url, window.location.href);
        // Ruta relativa (recursos de la app) o https; el catálogo remoto no puede pedir http:, file: ni asset:.
        const isRelative = !/^[a-z][a-z0-9+.-]*:/i.test(String(url));
        if (!isRelative && parsed.protocol !== 'https:') throw new Error('esquema no permitido');
        src = url === LOGO_FULL ? LOGO_CARD : parsed.href;
    } catch { /* se usa el fallback */ }
    img.addEventListener('error', () => {
        if (!img.src.endsWith(fallback)) img.src = fallback;
    }, { once: true });
    img.addEventListener('load', () => img.classList.add('loaded'), { once: true });
    img.src = src;
    return img;
}
