export function placeholders(count, kind = 'row') {
    return Array.from({ length: count }, () => {
        const node = document.createElement('div');
        node.className = 'skeleton-card loading-' + kind;
        node.setAttribute('aria-hidden', 'true');
        return node;
    });
}
