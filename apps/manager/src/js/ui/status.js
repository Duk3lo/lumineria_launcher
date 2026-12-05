export function updateStatus(text, color) {
    const statusPanel = document.getElementById('status-panel');
    const statusDot = document.getElementById('connection-status-dot');

    if (statusPanel) statusPanel.innerText = text;
    if (statusDot && color) statusDot.style.color = color;
}
