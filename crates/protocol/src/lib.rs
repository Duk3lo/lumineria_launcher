use serde::{Deserialize, Serialize};

/// Versión del protocolo manager ↔ agente. Súbela cada vez que un cambio en
/// los mensajes rompa la compatibilidad con la versión anterior.
pub const PROTOCOL_VERSION: u32 = 1;

/// El mensaje JSON con base64 debe caber en los 64 MiB del WebSocket.
pub const MAX_LOCAL_PACK: usize = 40 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerStatus {
    Running,
    Stopped,
    Restarting,
    Missing,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginSource {
    Modrinth,
    Github,
    Direct,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VelocityPluginEntry {
    pub source: PluginSource,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerInfo {
    #[serde(default)]
    pub has_pack: bool,
    #[serde(default)]
    pub saved_server: bool,
    #[serde(default)]
    pub engine_build: Option<String>,
    #[serde(default)]
    pub source_pack: Option<String>,
    #[serde(default)]
    pub pack_revision: Option<String>,
    pub id: String,
    pub display_name: String,
    pub server_type: String,
    pub port: u16,
    pub mc_version: String,
    pub mod_source: String,
    pub status: ServerStatus,
    /// Solo publica el pack: el servidor de juego está en otro sitio.
    #[serde(default)]
    pub pack_only: bool,
    /// `server-icon.png` actual en base64 (PNG de 64x64), para las tarjetas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Entrada del pack en el catálogo; `None` si no está publicado.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publication: Option<PackPublication>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackPublication {
    pub key: String,
    pub featured: bool,
    /// El pack cambió desde la última publicación.
    pub pending: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileNode {
    pub name: String,
    pub is_dir: bool,
    pub path: String,
    pub children: Option<Vec<FileNode>>,
}

/// Cómo se ejecuta un servidor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeKind {
    /// Contenedor podman/docker (el modo de los servidores anteriores).
    #[default]
    Container,
    /// Proceso Java directo, sin contenedores.
    Process,
    /// Solo el pack para los jugadores: el servidor está en otro sitio.
    PackOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectMode {
    Pack,
    Server,
    Both,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfigParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_pack: Option<String>,
    pub display_name: String,
    pub server_type: String,
    pub mc_version: String,
    pub loader_version: Option<String>,
    pub port: u16,
    pub min_ram: String,
    pub max_ram: String,
    pub online_mode: bool,
    pub enforce_secure_profile: bool,
    /// Un manager antiguo no lo envía: contenedor, como siempre.
    #[serde(default)]
    pub runtime: RuntimeKind,
}

pub use lumineria_common::catalog::PackServer;

/// Cambio del servidor de un pack al republicarlo.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackServerUpdate {
    /// Conserva el que ya está en modpacks.json.
    #[default]
    Keep,
    Set(PackServer),
    Clear,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackwizImage {
    pub filename: String,
    pub data_base64: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileScope {
    Packwiz,
    ServerRoot,
}

/// Qué era lo que se movió a la papelera.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrashKind {
    File,
    Folder,
    Mod,
    Plugin,
    Server,
}

/// Elemento de la papelera del agente (`<root>/.trash/<id>/`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrashItem {
    pub id: String,
    /// Ruta original relativa a la carpeta raíz del agente, con `/`.
    pub original_path: String,
    pub kind: TrashKind,
    pub server: Option<String>,
    /// Fecha del borrado en ISO 8601 UTC (`2026-12-05T10:20:30Z`).
    pub deleted_at: String,
}

/// Copia de seguridad de los mundos de un servidor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupInfo {
    pub name: String,
    pub size_bytes: u64,
    /// Fecha de creación en ISO 8601 UTC.
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientRequest {
    /// Primer mensaje obligatorio al abrir el WebSocket.
    Hello {
        version: u32,
        client: String,
    },
    ListServers,
    StartServer {
        id: String,
    },
    SetMotd {
        id: String,
        motd: String,
    },
    SetPort {
        id: String,
        port: u16,
    },
    SyncVelocityPlugins {
        id: String,
    },
    ListVelocityPlugins {
        id: String,
    },
    AddVelocityPlugin {
        id: String,
        source: PluginSource,
        value: String,
    },
    RemoveVelocityPlugin {
        id: String,
        source: PluginSource,
        value: String,
    },
    SetVelocityMcVersionHint {
        id: String,
        mc_version: Option<String>,
    },
    ListPackwizFiles {
        id: String,
        scope: FileScope,
    },
    SyncPackToServer {
        id: String,
    },
    UpdateServer {
        id: String,
        loader_version: Option<String>,
        update_mods: bool,
        update_engine: bool,
        #[serde(default)]
        force: bool,
    },
    UploadServerIcon {
        id: String,
        data_base64: String,
    },
    CreateDirectory {
        id: String,
        path: String,
        scope: FileScope,
    },
    ReadFile {
        id: String,
        path: String,
        scope: FileScope,
    },
    WriteFile {
        id: String,
        path: String,
        content: String,
        scope: FileScope,
    },
    MoveFile {
        id: String,
        from: String,
        to: String,
        scope: FileScope,
    },
    DeleteFile {
        id: String,
        path: String,
        scope: FileScope,
    },
    SendConsoleCommand {
        id: String,
        command: String,
    },
    StopServer {
        id: String,
    },
    /// Parada forzosa e inmediata (SIGKILL): no guarda el mundo.
    KillServer {
        id: String,
    },
    RestartServer {
        id: String,
    },
    SyncMods {
        id: String,
    },
    SubscribeLogs {
        id: String,
    },
    UnsubscribeLogs {
        id: String,
    },
    DeleteServer {
        id: String,
    },
    RecreateContainer {
        id: String,
    },
    StartStack,
    StopStack,
    RestartStack,

    SetPublishConfig {
        ssh_host: Option<String>,
        remote_base: String,
        domain: String,
        /// `usuario/repositorio` de GitHub Pages; `None` o vacío = sin GitHub.
        #[serde(default)]
        github_repo: Option<String>,
        /// `None`/vacío = conservar el token guardado en el agente; `"-"` = borrarlo.
        #[serde(default)]
        github_token: Option<String>,
    },
    GetPublishConfig,
    /// Trae ahora lo publicado (capacidad `published_sync`).
    SyncPublished,
    /// Sustituye el acceso de una sesión de GitHub, que vence a las 8 horas (capacidad
    /// `github_login`). No toca un token pegado a mano.
    RenewGithubToken {
        token: String,
    },
    ExportProject {
        id: String,
        invitation: Option<(u16, u16)>,
    },
    SharePack {
        data_base64: String,
        hours: u16,
        uses: u16,
    },
    ManageInvite {
        code: String,
        revoke: bool,
    },

    /// Destaca un pack ya publicado en "Jugar ahora", o deja de destacarlo.
    SetPackFeatured {
        id: String,
        featured: bool,
    },
    /// Guarda la marca del estudio y la publica. Sin `logo` o `cover` se conserva el anterior.
    /// Con `id`, es la marca de ese pack; un nombre vacío la quita y vuelve a la general.
    SetStudio {
        #[serde(default)]
        id: Option<String>,
        studio: lumineria_common::studio::Studio,
        logo: Option<PackwizImage>,
        #[serde(default)]
        cover: Option<PackwizImage>,
    },
    GetStudio {
        #[serde(default)]
        id: Option<String>,
    },

    ChangeProjectMode {
        id: String,
        mode: ProjectMode,
        config: Option<ServerConfigParams>,
    },
    CreateServer {
        id: String,
        config: ServerConfigParams,
    },
    AddModPackwiz {
        id: String,
        query: String,
        category: String,
    },
    RemoveModPackwiz {
        id: String,
        query: String,
    },
    /// Importa al pack los mods y la configuración de una versión de un modpack de Modrinth.
    /// Descarga un datapack de Modrinth a `<mundo>/datapacks` (Paper/Folia).
    AddDatapack {
        id: String,
        project_id: String,
    },
    ImportModpack {
        id: String,
        project_id: String,
        version_id: String,
    },
    ImportLocalPack {
        id: String,
        data_base64: String,
    },
    UploadModPackwiz {
        id: String,
        filename: String,
        data_base64: String,
        folder: String,
        scope: FileScope,
    },
    PublishPackwiz {
        #[serde(default)]
        bridge: Option<lumineria_common::bridge::Mode>,
        id: String,
        pack_key: String,
        image: Option<PackwizImage>,
        /// `None` conserva el valor de modpacks.json; `Some` lo cambia.
        #[serde(default)]
        featured: Option<bool>,
        /// Servidor del pack: conservar, fijar o quitar.
        #[serde(default)]
        server: PackServerUpdate,
    },
    UnpublishPackwiz {
        id: String,
        pack_key: String,
    },
    ListPackwizMods {
        id: String,
    },
    /// Lee las dependencias de los mods del pack e instala las que falten.
    VerifyPackwizDependencies {
        id: String,
    },
    ChangePackwizModSide {
        id: String,
        toml_path: String,
        side: String,
    },
    /// Página que se enseña al jugador para un mod del estudio (cuenta de GitHub).
    SetModWebsite {
        id: String,
        toml_path: String,
        website: String,
    },
    AutoUpdateServer {
        id: String,
    },
    ListTrash,
    RestoreTrash {
        id: String,
    },
    EmptyTrash,
    DeleteTrashItem {
        id: String,
    },
    ListBackups {
        id: String,
    },
    CreateBackup {
        id: String,
        name: String,
    },
    RestoreBackup {
        id: String,
        name: String,
    },
    DeleteBackup {
        id: String,
        name: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackQuota {
    pub used: u64,
    pub file_limit: u64,
    pub pack_limit: u64,
    pub oversized: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerEvent {
    /// Respuesta al `Hello` cuando las versiones del protocolo coinciden.
    Welcome {
        #[serde(default)]
        capabilities: Vec<String>,
        version: u32,
        agent_version: String,
        /// Runtimes de servidor disponibles (`podman`, `docker`...). Un agente
        /// antiguo no lo envía.
        #[serde(default)]
        runtimes: Vec<String>,
    },
    Servers {
        servers: Vec<ServerInfo>,
    },
    VelocityPluginsList {
        id: String,
        plugins: Vec<VelocityPluginEntry>,
    },
    ConsoleResponse {
        id: String,
        response: String,
    },
    PackwizFilesList {
        id: String,
        scope: FileScope,
        files: Vec<FileNode>,
    },
    FileContent {
        id: String,
        path: String,
        scope: FileScope,
        content: Option<String>,
    },
    LogLine {
        id: String,
        line: String,
    },
    StatusChanged {
        id: String,
        status: ServerStatus,
    },
    Ack {
        ok: bool,
        message: Option<String>,
    },
    Error {
        message: String,
    },
    /// La petición necesita un runtime (podman/docker) que no existe en el agente.
    RuntimeUnavailable {
        message: String,
    },
    Studio {
        #[serde(default)]
        id: Option<String>,
        /// El pack no tiene marca propia: `studio` es la general.
        #[serde(default)]
        inherited: bool,
        studio: Option<Box<lumineria_common::studio::Studio>>,
    },
    ProjectFile {
        id: String,
        data_base64: String,
    },
    PackInvite {
        code: String,
        title: String,
        downloads: u32,
        remaining: Option<u16>,
        minutes: u64,
        revoked: bool,
    },
    PublishConfig {
        ssh_host: Option<String>,
        remote_base: String,
        domain: String,
        #[serde(default)]
        github_repo: Option<String>,
        /// El token nunca se devuelve: solo si hay uno guardado.
        #[serde(default)]
        github_token_set: bool,
    },
    InstallProgress {
        id: String,
        step: String,
        percentage: u8,
    },
    PackwizLog {
        id: String,
        line: String,
    },
    PackwizModsList {
        #[serde(default)]
        quota: Option<PackQuota>,
        id: String,
        mods: Vec<PackwizMod>,
    },
    TrashList {
        items: Vec<TrashItem>,
    },
    /// Algo se movió a la papelera por una acción del usuario (permite deshacer).
    Trashed {
        item: TrashItem,
    },
    /// Se trajo lo publicado; sin cambios ni avisos, todo estaba al día.
    Synced {
        changes: Vec<String>,
        warnings: Vec<String>,
    },
    /// Otra persona conectada al mismo agente pidió un cambio.
    Activity {
        user: String,
        action: String,
        server: Option<String>,
    },
    /// Un elemento volvió a su sitio original.
    TrashRestored {
        item: TrashItem,
    },
    BackupList {
        id: String,
        backups: Vec<BackupInfo>,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PackwizMod {
    /// Hash del JAR (sha1, sha256 o sha512) y enlace de GitHub, para reconocer una release del estudio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_release: Option<String>,
    /// Mod propio cuyo JAR ya no está en el pack: hay que volver a subirlo.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub missing_file: bool,
    pub name: String,
    pub filename: String,
    pub toml_path: String,
    pub side: String,
    pub category: String,
    /// Icono del mod (CDN de Modrinth), si se conoce.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_url: Option<String>,
    /// Página del mod (Modrinth, CurseForge o el repositorio de GitHub), si se conoce.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub website: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id() -> String {
        "srv".to_string()
    }

    fn config() -> ServerConfigParams {
        ServerConfigParams {
            display_name: "Survival".into(),
            server_type: "neoforge".into(),
            mc_version: "1.21.1".into(),
            loader_version: Some("21.1.1".into()),
            port: 25565,
            min_ram: "2G".into(),
            max_ram: "4G".into(),
            online_mode: true,
            enforce_secure_profile: false,
            runtime: RuntimeKind::Process,
            source_pack: None,
        }
    }

    fn trash_item() -> TrashItem {
        TrashItem {
            id: "1-a".into(),
            original_path: "srv/mods/a.jar".into(),
            kind: TrashKind::Mod,
            server: Some(id()),
            deleted_at: "2026-12-05T10:20:30Z".into(),
        }
    }

    fn all_requests() -> Vec<ClientRequest> {
        vec![
            ClientRequest::Hello {
                version: PROTOCOL_VERSION,
                client: "manager/0.1".into(),
            },
            ClientRequest::ListServers,
            ClientRequest::StartServer { id: id() },
            ClientRequest::SetMotd {
                id: id(),
                motd: "hola".into(),
            },
            ClientRequest::SetPort {
                id: id(),
                port: 25566,
            },
            ClientRequest::SyncVelocityPlugins { id: id() },
            ClientRequest::ListVelocityPlugins { id: id() },
            ClientRequest::AddVelocityPlugin {
                id: id(),
                source: PluginSource::Modrinth,
                value: "luckperms".into(),
            },
            ClientRequest::RemoveVelocityPlugin {
                id: id(),
                source: PluginSource::Github,
                value: "a/b".into(),
            },
            ClientRequest::SetVelocityMcVersionHint {
                id: id(),
                mc_version: Some("1.21".into()),
            },
            ClientRequest::ListPackwizFiles {
                id: id(),
                scope: FileScope::Packwiz,
            },
            ClientRequest::SyncPackToServer { id: id() },
            ClientRequest::UpdateServer {
                id: id(),
                loader_version: None,
                update_mods: true,
                update_engine: false,
                force: true,
            },
            ClientRequest::UploadServerIcon {
                id: id(),
                data_base64: "AAAA".into(),
            },
            ClientRequest::CreateDirectory {
                id: id(),
                path: "a".into(),
                scope: FileScope::ServerRoot,
            },
            ClientRequest::ReadFile {
                id: id(),
                path: "a".into(),
                scope: FileScope::Packwiz,
            },
            ClientRequest::WriteFile {
                id: id(),
                path: "a".into(),
                content: "x".into(),
                scope: FileScope::Packwiz,
            },
            ClientRequest::MoveFile {
                id: id(),
                from: "a".into(),
                to: "b".into(),
                scope: FileScope::ServerRoot,
            },
            ClientRequest::DeleteFile {
                id: id(),
                path: "a".into(),
                scope: FileScope::ServerRoot,
            },
            ClientRequest::SendConsoleCommand {
                id: id(),
                command: "list".into(),
            },
            ClientRequest::StopServer { id: id() },
            ClientRequest::KillServer { id: id() },
            ClientRequest::RestartServer { id: id() },
            ClientRequest::SyncMods { id: id() },
            ClientRequest::SubscribeLogs { id: id() },
            ClientRequest::UnsubscribeLogs { id: id() },
            ClientRequest::DeleteServer { id: id() },
            ClientRequest::RecreateContainer { id: id() },
            ClientRequest::StartStack,
            ClientRequest::StopStack,
            ClientRequest::RestartStack,
            ClientRequest::SetPublishConfig {
                ssh_host: Some("vps".into()),
                remote_base: "~/l".into(),
                domain: "https://x".into(),
                github_repo: Some("u/r".into()),
                github_token: None,
            },
            ClientRequest::GetPublishConfig,
            ClientRequest::SyncPublished,
            ClientRequest::RenewGithubToken {
                token: "ghu_x".into(),
            },
            ClientRequest::CreateServer {
                id: id(),
                config: config(),
            },
            ClientRequest::AddModPackwiz {
                id: id(),
                query: "jei".into(),
                category: "mods".into(),
            },
            ClientRequest::RemoveModPackwiz {
                id: id(),
                query: "jei".into(),
            },
            ClientRequest::AddDatapack {
                id: id(),
                project_id: "abc".into(),
            },
            ClientRequest::ImportModpack {
                id: id(),
                project_id: "AAAA".into(),
                version_id: "BBBB".into(),
            },
            ClientRequest::ImportLocalPack {
                id: id(),
                data_base64: "AAAA".into(),
            },
            ClientRequest::UploadModPackwiz {
                id: id(),
                filename: "a.jar".into(),
                data_base64: "AAAA".into(),
                folder: "mods".into(),
                scope: FileScope::Packwiz,
            },
            ClientRequest::PublishPackwiz {
                bridge: None,
                id: id(),
                pack_key: "pack".into(),
                image: Some(PackwizImage {
                    filename: "i.png".into(),
                    data_base64: "AAAA".into(),
                }),
                featured: Some(true),
                server: PackServerUpdate::Set(PackServer {
                    address: "mc.example.org".into(),
                    port: 25565,
                }),
            },
            ClientRequest::UnpublishPackwiz {
                id: id(),
                pack_key: "pack".into(),
            },
            ClientRequest::ListPackwizMods { id: id() },
            ClientRequest::VerifyPackwizDependencies { id: id() },
            ClientRequest::ChangePackwizModSide {
                id: id(),
                toml_path: "mods/a.pw.toml".into(),
                side: "client".into(),
            },
            ClientRequest::AutoUpdateServer { id: id() },
            ClientRequest::ListTrash,
            ClientRequest::RestoreTrash { id: id() },
            ClientRequest::EmptyTrash,
            ClientRequest::DeleteTrashItem { id: id() },
            ClientRequest::ListBackups { id: id() },
            ClientRequest::CreateBackup {
                id: id(),
                name: "a".into(),
            },
            ClientRequest::RestoreBackup {
                id: id(),
                name: "a".into(),
            },
            ClientRequest::DeleteBackup {
                id: id(),
                name: "a".into(),
            },
        ]
    }

    fn all_events() -> Vec<ServerEvent> {
        vec![
            ServerEvent::Welcome {
                capabilities: vec![],
                version: PROTOCOL_VERSION,
                agent_version: "0.1.0".into(),
                runtimes: vec!["podman".into()],
            },
            ServerEvent::RuntimeUnavailable {
                message: "sin runtime".into(),
            },
            ServerEvent::Servers {
                servers: vec![ServerInfo {
                    has_pack: false,
                    saved_server: false,
                    id: id(),
                    display_name: "S".into(),
                    server_type: "paper".into(),
                    port: 25565,
                    mc_version: "1.21".into(),
                    mod_source: "none".into(),
                    status: ServerStatus::Running,
                    pack_only: false,
                    engine_build: None,
                    source_pack: None,
                    pack_revision: None,
                    icon: None,
                    publication: None,
                }],
            },
            ServerEvent::VelocityPluginsList {
                id: id(),
                plugins: vec![VelocityPluginEntry {
                    source: PluginSource::Direct,
                    value: "https://x/y.jar".into(),
                }],
            },
            ServerEvent::ConsoleResponse {
                id: id(),
                response: "ok".into(),
            },
            ServerEvent::PackwizFilesList {
                id: id(),
                scope: FileScope::Packwiz,
                files: vec![FileNode {
                    name: "mods".into(),
                    is_dir: true,
                    path: "mods".into(),
                    children: Some(vec![]),
                }],
            },
            ServerEvent::FileContent {
                id: id(),
                path: "a".into(),
                scope: FileScope::ServerRoot,
                content: None,
            },
            ServerEvent::LogLine {
                id: id(),
                line: "x".into(),
            },
            ServerEvent::StatusChanged {
                id: id(),
                status: ServerStatus::Missing,
            },
            ServerEvent::Ack {
                ok: true,
                message: Some("hecho".into()),
            },
            ServerEvent::Error {
                message: "mal".into(),
            },
            ServerEvent::PublishConfig {
                ssh_host: None,
                remote_base: "~/l".into(),
                domain: "https://x".into(),
                github_repo: Some("u/r".into()),
                github_token_set: true,
            },
            ServerEvent::InstallProgress {
                id: id(),
                step: "Descargando".into(),
                percentage: 50,
            },
            ServerEvent::PackwizLog {
                id: id(),
                line: "x".into(),
            },
            ServerEvent::PackwizModsList {
                quota: None,
                id: id(),
                mods: vec![PackwizMod {
                    name: "JEI".into(),
                    filename: "jei.jar".into(),
                    toml_path: "mods/jei.pw.toml".into(),
                    side: "both".into(),
                    category: "mods".into(),
                    ..Default::default()
                }],
            },
            ServerEvent::TrashList {
                items: vec![trash_item()],
            },
            ServerEvent::Trashed { item: trash_item() },
            ServerEvent::Synced {
                changes: vec!["p actualizado".into()],
                warnings: vec![],
            },
            ServerEvent::TrashRestored { item: trash_item() },
            ServerEvent::BackupList {
                id: id(),
                backups: vec![BackupInfo {
                    name: "a".into(),
                    size_bytes: 10,
                    created_at: "2026-12-05T10:20:30Z".into(),
                }],
            },
        ]
    }

    #[test]
    fn every_client_request_round_trips() {
        for request in all_requests() {
            let json = serde_json::to_string(&request).unwrap();
            let back: ClientRequest = serde_json::from_str(&json).unwrap();
            assert_eq!(serde_json::to_string(&back).unwrap(), json);
        }
    }

    #[test]
    fn every_server_event_round_trips() {
        for event in all_events() {
            let json = serde_json::to_string(&event).unwrap();
            let back: ServerEvent = serde_json::from_str(&json).unwrap();
            assert_eq!(serde_json::to_string(&back).unwrap(), json);
        }
    }

    #[test]
    fn hello_uses_the_documented_wire_format() {
        let json = serde_json::to_string(&ClientRequest::Hello {
            version: 1,
            client: "m".into(),
        })
        .unwrap();
        assert_eq!(json, r#"{"type":"hello","version":1,"client":"m"}"#);
    }

    #[test]
    fn publish_without_new_fields_keeps_pack_values() {
        let old = r#"{"type":"publish_packwiz","id":"s","pack_key":"p","image":null}"#;
        match serde_json::from_str::<ClientRequest>(old).unwrap() {
            ClientRequest::PublishPackwiz {
                featured, server, ..
            } => {
                assert_eq!(featured, None);
                assert_eq!(server, PackServerUpdate::Keep);
            }
            other => panic!("inesperado: {other:?}"),
        }
    }

    #[test]
    fn old_update_server_without_force_still_parses() {
        let old = r#"{"type":"update_server","id":"s","loader_version":null,
            "update_mods":true,"update_engine":false}"#;
        match serde_json::from_str::<ClientRequest>(old).unwrap() {
            ClientRequest::UpdateServer { force, .. } => assert!(!force),
            other => panic!("variante inesperada: {other:?}"),
        }
    }

    #[test]
    fn old_welcome_without_runtimes_still_parses() {
        let old = r#"{"type":"welcome","version":1,"agent_version":"0.1.0"}"#;
        match serde_json::from_str::<ServerEvent>(old).unwrap() {
            ServerEvent::Welcome {
                runtimes,
                capabilities,
                ..
            } => assert!(runtimes.is_empty() && capabilities.is_empty()),
            other => panic!("variante inesperada: {other:?}"),
        }
    }

    #[test]
    fn old_server_config_without_runtime_defaults_to_container() {
        let old = r#"{"display_name":"S","server_type":"paper","mc_version":"1.21",
            "loader_version":null,"port":25565,"min_ram":"1G","max_ram":"2G",
            "online_mode":true,"enforce_secure_profile":false}"#;
        let config: ServerConfigParams = serde_json::from_str(old).unwrap();
        assert_eq!(config.runtime, RuntimeKind::Container);
    }
}
