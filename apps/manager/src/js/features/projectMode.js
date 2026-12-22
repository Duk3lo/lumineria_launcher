export function projectMode(server) {
    if (server.pack_only) return 'pack';
    return server.has_pack ? 'both' : 'server';
}

export function matchesFilter(server, filter) {
    if (filter === 'all') return true;
    return filter === 'packs' ? projectMode(server) !== 'server' : !server.pack_only;
}

export function modeOptions(server) {
    if (!['fabric', 'forge', 'neoforge'].includes(server.server_type)) return [];
    if (server.pack_only && !server.saved_server) return ['pack', 'both'];
    return ['pack', 'both', 'server'];
}

export const modeLabels = { pack: 'Solo modpack', both: 'Modpack + servidor', server: 'Solo servidor' };
