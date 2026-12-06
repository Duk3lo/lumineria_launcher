export function switchTab(tab) {
    const btnLocal = document.getElementById('btn-nav-local');
    const btnRemote = document.getElementById('btn-nav-remote');
    const viewConn = document.getElementById('view-connection');
    const setupLocal = document.getElementById('local-setup');
    const setupRemote = document.getElementById('remote-setup');
    const viewGrid = document.getElementById('view-grid');
    const viewDetail = document.getElementById('view-server-detail');
    const title = document.getElementById('conn-title');
    const subtitle = document.getElementById('conn-subtitle');
    document.getElementById('view-trash')?.classList.add('hidden');
    document.getElementById('btn-nav-trash')?.classList.remove('active');
    document.getElementById('view-publish-settings')?.classList.add('hidden');
    document.getElementById('btn-publish-settings')?.classList.remove('active');

    if (tab === 'local') {
        if (btnLocal) btnLocal.classList.add('active');
        if (btnRemote) btnRemote.classList.remove('active');
        
        if (viewGrid) viewGrid.classList.add('hidden');
        if (viewDetail) viewDetail.classList.add('hidden');
        if (viewConn) viewConn.classList.remove('hidden');
        
        if (setupLocal) setupLocal.classList.remove('hidden');
        if (setupRemote) setupRemote.classList.add('hidden');
        if (title) title.innerText = "Modo Local";
        if (subtitle) subtitle.textContent = "El agente corre en este equipo y gestiona la carpeta de servidores que elijas. Ideal para jugar o probar en tu propia máquina.";
    } else if (tab === 'remote') {
        if (btnRemote) btnRemote.classList.add('active');
        if (btnLocal) btnLocal.classList.remove('active');
        
        if (viewGrid) viewGrid.classList.add('hidden');
        if (viewDetail) viewDetail.classList.add('hidden');
        if (viewConn) viewConn.classList.remove('hidden');
        
        if (setupLocal) setupLocal.classList.add('hidden');
        if (setupRemote) setupRemote.classList.remove('hidden');
        if (title) title.innerText = "Modo Remoto";
        if (subtitle) subtitle.textContent = "Te conectas a un agente que corre en otro equipo, como un VPS. Usa wss:// o un túnel SSH: la dirección lleva el token de acceso, que no se guarda en las conexiones recientes.";
    }
}

export function initTabs() {
    const btnLocal = document.getElementById('btn-nav-local');
    const btnRemote = document.getElementById('btn-nav-remote');

    if (btnLocal) btnLocal.onclick = () => switchTab('local');
    if (btnRemote) btnRemote.onclick = () => switchTab('remote');
}