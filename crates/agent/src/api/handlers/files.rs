use super::super::state::AppState;
use super::packwiz::refresh_or_warn;
use super::super::utils::{base_dir_for_scope, resolve_in_server};
use protocol::ServerEvent;
use tokio::sync::mpsc;

pub(crate) async fn list_files(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    scope: protocol::FileScope,
) {
    let tx_clone = tx.clone();
    let root_clone = state.root.clone();
    tokio::spawn(async move {
        let base = match resolve_in_server(&root_clone, &id, scope, "").await {
            Ok(p) => p,
            Err(e) => {
                let _ = tx_clone.send(ServerEvent::Error {
                    message: e.to_string(),
                });
                return;
            }
        };
        let mut files = crate::build_file_tree(&base, "").await;

        if scope == protocol::FileScope::ServerRoot {
            let exclude = ["packwiz", "libraries", "cache", ".git"];
            files.retain(|n| !(n.is_dir && exclude.contains(&n.name.as_str())));
        }

        let _ = tx_clone.send(ServerEvent::PackwizFilesList { id, scope, files });
    });
}

pub(crate) async fn read_file(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    path: String,
    scope: protocol::FileScope,
) {
    let tx_clone = tx.clone();
    let root_clone = state.root.clone();
    tokio::spawn(async move {
        let file_path = match resolve_in_server(&root_clone, &id, scope, &path).await {
            Ok(p) => p,
            Err(e) => {
                let _ = tx_clone.send(ServerEvent::Error {
                    message: e.to_string(),
                });
                return;
            }
        };
        let content = tokio::fs::read_to_string(&file_path).await.ok();
        let _ = tx_clone.send(ServerEvent::FileContent {
            id,
            path,
            scope,
            content,
        });
    });
}

pub(crate) async fn write_file(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    path: String,
    content: String,
    scope: protocol::FileScope,
) {
    let tx_clone = tx.clone();
    let root_clone = state.root.clone();
    tokio::spawn(async move {
        let file_path = match resolve_in_server(&root_clone, &id, scope, &path).await {
            Ok(p) => p,
            Err(e) => {
                let _ = tx_clone.send(ServerEvent::Error {
                    message: e.to_string(),
                });
                return;
            }
        };
        if tokio::fs::write(&file_path, content).await.is_ok() {
            let _ = tx_clone.send(ServerEvent::Ack {
                ok: true,
                message: Some("Archivo guardado".into()),
            });
        } else {
            let _ = tx_clone.send(ServerEvent::Error {
                message: "Error al guardar el archivo".into(),
            });
        }
    });
}

pub(crate) async fn delete_file(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    path: String,
    scope: protocol::FileScope,
) {
    let tx_clone = tx.clone();
    let root_clone = state.root.clone();
    tokio::spawn(async move {
        let base = base_dir_for_scope(&root_clone, &id, scope);
        let file_path = match resolve_in_server(&root_clone, &id, scope, &path).await {
            Ok(p) => p,
            Err(e) => {
                let _ = tx_clone.send(ServerEvent::Error {
                    message: e.to_string(),
                });
                return;
            }
        };

        if file_path == base || file_path == root_clone.join(&id) {
            let _ = tx_clone.send(ServerEvent::Error {
                message: "No se puede eliminar la carpeta raíz.".into(),
            });
            return;
        }
        let is_dir = tokio::fs::symlink_metadata(&file_path)
            .await
            .map(|m| m.is_dir())
            .unwrap_or(false);
        let rel = file_path
            .strip_prefix(&*root_clone)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let kind = super::trash::kind_for(&rel, is_dir);
        if let Err(e) =
            super::trash::trash_path(&root_clone, &tx_clone, &file_path, kind, &id).await
        {
            let _ = tx_clone.send(ServerEvent::Error {
                message: e.to_string(),
            });
            return;
        }

        if scope == protocol::FileScope::Packwiz {
            refresh_or_warn(&base, &id, &tx_clone).await;
        }

        let _ = tx_clone.send(ServerEvent::Ack {
            ok: true,
            message: None,
        });
    });
}

pub(crate) async fn create_directory(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    path: String,
    scope: protocol::FileScope,
) {
    let tx_clone = tx.clone();
    let root_clone = state.root.clone();
    tokio::spawn(async move {
        let dir_path = match resolve_in_server(&root_clone, &id, scope, &path).await {
            Ok(p) => p,
            Err(e) => {
                let _ = tx_clone.send(ServerEvent::Error {
                    message: e.to_string(),
                });
                return;
            }
        };

        if let Err(e) = tokio::fs::create_dir_all(&dir_path).await {
            let _ = tx_clone.send(ServerEvent::Error {
                message: format!("Error al crear carpeta: {}", e),
            });
        } else {
            let _ = tx_clone.send(ServerEvent::Ack {
                ok: true,
                message: Some(format!("Carpeta {} creada", path)),
            });
        }
    });
}

pub(crate) async fn move_file(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    id: String,
    from: String,
    to: String,
    scope: protocol::FileScope,
) {
    let tx_clone = tx.clone();
    let root_clone = state.root.clone();
    tokio::spawn(async move {
        let base = base_dir_for_scope(&root_clone, &id, scope);

        let from_path = match resolve_in_server(&root_clone, &id, scope, &from).await {
            Ok(p) => p,
            Err(e) => {
                let _ = tx_clone.send(ServerEvent::Error {
                    message: e.to_string(),
                });
                return;
            }
        };
        let to_path = match resolve_in_server(&root_clone, &id, scope, &to).await {
            Ok(p) => p,
            Err(e) => {
                let _ = tx_clone.send(ServerEvent::Error {
                    message: e.to_string(),
                });
                return;
            }
        };

        if !from_path.exists() {
            let _ = tx_clone.send(ServerEvent::Error {
                message: format!("'{from}' no existe."),
            });
            return;
        }
        if to_path.exists() {
            let _ = tx_clone.send(ServerEvent::Error {
                message: format!("Ya existe algo en '{to}'."),
            });
            return;
        }
        if from_path.is_dir() && to_path.starts_with(&from_path) {
            let _ = tx_clone.send(ServerEvent::Error {
                message: "No podés mover una carpeta dentro de sí misma.".into(),
            });
            return;
        }

        if let Some(parent) = to_path.parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }

        if let Err(e) = tokio::fs::rename(&from_path, &to_path).await {
            let _ = tx_clone.send(ServerEvent::Error {
                message: format!("No pude mover '{from}' a '{to}': {e}"),
            });
            return;
        }

        if scope == protocol::FileScope::Packwiz {
            refresh_or_warn(&base, &id, &tx_clone).await;
        }

        let _ = tx_clone.send(ServerEvent::Ack {
            ok: true,
            message: Some(format!("Movido a '{to}'")),
        });
    });
}
