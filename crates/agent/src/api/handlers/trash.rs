use super::super::state::AppState;
use crate::system::packwiz;
use crate::trash::{Trash, TrashError};
use protocol::{ServerEvent, TrashItem, TrashKind};
use std::path::Path;
use tokio::sync::mpsc;

type Tx = mpsc::UnboundedSender<ServerEvent>;

fn send_error(tx: &Tx, e: TrashError) {
    let _ = tx.send(ServerEvent::Error {
        message: e.to_string(),
    });
}

/// Tipo de elemento según su ruta relativa a la raíz del agente.
pub(crate) fn kind_for(rel: &str, is_dir: bool) -> TrashKind {
    if is_dir {
        TrashKind::Folder
    } else if rel.ends_with(".pw.toml") || (rel.contains("/mods/") && rel.ends_with(".jar")) {
        TrashKind::Mod
    } else if rel.contains("/plugins/") && rel.ends_with(".jar") {
        TrashKind::Plugin
    } else {
        TrashKind::File
    }
}

/// Mueve `path` a la papelera y avisa al cliente para que pueda deshacerlo.
pub(crate) async fn trash_path(
    root: &Path,
    tx: &Tx,
    path: &Path,
    kind: TrashKind,
    server: &str,
) -> Result<TrashItem, TrashError> {
    let item = Trash::new(root).put(path, kind, Some(server)).await?;
    let _ = tx.send(ServerEvent::Trashed { item: item.clone() });
    Ok(item)
}

pub(crate) async fn list_trash(state: &AppState, tx: &Tx) {
    match Trash::new(&state.root).list().await {
        Ok(items) => {
            let _ = tx.send(ServerEvent::TrashList { items });
        }
        Err(e) => send_error(tx, e),
    }
}

pub(crate) async fn restore_trash(state: &AppState, tx: &Tx, id: String) {
    let root = state.root.clone();
    let tx = tx.clone();
    // Aparte: reindexar puede tener que esperar a que se instale packwiz.
    tokio::spawn(async move {
        match Trash::new(&root).restore(&id).await {
            Ok(item) => {
                let mut note = refresh_packwiz_index(&root, &item).await;
                if item.kind == TrashKind::Server {
                    note += &recreate_environment(&root, &item.original_path).await;
                }
                let _ = tx.send(ServerEvent::TrashRestored { item: item.clone() });
                let _ = tx.send(ServerEvent::Ack {
                    ok: true,
                    message: Some(format!("Restaurado: {}{note}", item.original_path)),
                });
            }
            Err(e) => send_error(&tx, e),
        }
    });
}

/// Un servidor restaurado perdió su contenedor al borrarse: se vuelve a crear
/// (en modo Java directo no hay nada que crear). Devuelve un aviso si falla.
async fn recreate_environment(root: &Path, id: &str) -> String {
    let env_text = tokio::fs::read_to_string(root.join(id).join("server.env"))
        .await
        .unwrap_or_default();
    let env = crate::api::utils::EnvFile::parse(&env_text);
    let server_type = env.get("SERVER_TYPE").unwrap_or("paper");
    let mc_version = env.get("MC_VERSION").unwrap_or("latest");
    match crate::runtime::prepare(id, &root.join(id), server_type, mc_version).await {
        Ok(()) => String::new(),
        Err(e) => format!(". Aviso: no pude recrear el entorno de ejecución ({e})"),
    }
}

/// Un mod restaurado dentro del pack necesita que packwiz reindexe.
/// Devuelve un aviso si falla.
async fn refresh_packwiz_index(root: &Path, item: &TrashItem) -> String {
    let (Some(server), true) = (&item.server, item.original_path.contains("/packwiz/")) else {
        return String::new();
    };
    match packwiz::refresh(&root.join(server).join("packwiz")).await {
        Ok(_) => String::new(),
        Err(e) => format!(". Aviso: no pude reindexar el pack ({e})"),
    }
}

pub(crate) async fn empty_trash(state: &AppState, tx: &Tx) {
    match Trash::new(&state.root).empty().await {
        Ok(n) => {
            let _ = tx.send(ServerEvent::Ack {
                ok: true,
                message: Some(format!("Papelera vaciada ({n} elemento(s))")),
            });
            list_trash(state, tx).await;
        }
        Err(e) => send_error(tx, e),
    }
}

pub(crate) async fn delete_trash_item(state: &AppState, tx: &Tx, id: String) {
    match Trash::new(&state.root).delete(&id).await {
        Ok(()) => {
            let _ = tx.send(ServerEvent::Ack {
                ok: true,
                message: Some("Eliminado definitivamente".into()),
            });
            list_trash(state, tx).await;
        }
        Err(e) => send_error(tx, e),
    }
}
