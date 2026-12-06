// Evita que se abra el menú del navegador (y con él «Inspeccionar elemento») y los
// atajos del inspector. Los menús propios de la app (p. ej. el del explorador de archivos)
// siguen funcionando porque este listener no detiene la propagación.

const BLOCKED_COMBOS = [
    (e) => e.key === 'F12',
    (e) => (e.ctrlKey || e.metaKey) && e.shiftKey && ['i', 'j', 'c'].includes(e.key.toLowerCase()),
    (e) => (e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'u',
];

export function initLockdown() {
    document.addEventListener('contextmenu', (e) => e.preventDefault(), true);
    document.addEventListener('keydown', (e) => {
        if (BLOCKED_COMBOS.some((blocked) => blocked(e))) e.preventDefault();
    }, true);
}
