// Devuelve la URL normalizada si es https, sin credenciales y su host está en la lista blanca; si no, null.
export function safeHttpsUrl(raw, allowedHosts) {
    if (!raw) return null;
    try {
        const url = new URL(raw);
        if (url.protocol !== 'https:' || url.username || url.password) return null;
        return allowedHosts.includes(url.hostname) ? url.href : null;
    } catch {
        return null;
    }
}
