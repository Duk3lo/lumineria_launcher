const SVG_NS = 'http://www.w3.org/2000/svg';
const SPRITE = 'assets/icons.svg';

/**
 * Crea un icono del sprite local (assets/icons.svg) con nodos DOM.
 * Decorativo (aria-hidden) salvo que se pase `label`.
 */
export function icon(name, { size, label } = {}) {
    const svg = document.createElementNS(SVG_NS, 'svg');
    svg.setAttribute('class', 'icon');
    if (size) {
        svg.setAttribute('width', String(size));
        svg.setAttribute('height', String(size));
    }
    if (label) {
        svg.setAttribute('role', 'img');
        svg.setAttribute('aria-label', label);
    } else {
        svg.setAttribute('aria-hidden', 'true');
        svg.setAttribute('focusable', 'false');
    }
    const use = document.createElementNS(SVG_NS, 'use');
    use.setAttribute('href', `${SPRITE}#i-${name}`);
    svg.appendChild(use);
    return svg;
}

/** Devuelve un fragmento con icono + texto, para botones y elementos de menú. */
export function iconText(name, text, opts) {
    const frag = document.createDocumentFragment();
    frag.append(icon(name, opts), document.createTextNode(text));
    return frag;
}
