// Creación de nodos sin innerHTML: los textos siempre entran como texto, así que
// nada que venga del servidor (nombres, MOTD, ficheros) puede inyectar HTML.

// h('div', { className, style, title, dataset: {...}, ...atributos }, ...hijos)
// Los hijos pueden ser nodos, strings (se insertan como texto) o null/false (se ignoran).
export function h(tag, props = {}, ...children) {
    const node = document.createElement(tag);
    for (const [key, value] of Object.entries(props)) {
        if (value === null || value === undefined || value === false) continue;
        if (key === 'className') node.className = value;
        else if (key === 'style') node.style.cssText = value;
        else if (key === 'dataset') Object.assign(node.dataset, value);
        else if (key === 'selected') node.selected = Boolean(value);
        else node.setAttribute(key, String(value));
    }
    for (const child of children.flat()) {
        if (child === null || child === undefined || child === false) continue;
        node.append(child instanceof Node ? child : String(child));
    }
    return node;
}

// Sustituye las opciones de un <select>. `items` son strings o { value, label }.
export function setOptions(select, items) {
    select.replaceChildren(...items.map(item => {
        const { value, label } = typeof item === 'object' ? item : { value: item, label: item };
        return h('option', { value }, label);
    }));
}
