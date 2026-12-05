use super::super::state::AppState;
use crate::api::utils::{expand_tilde, normalize_base_url};
use crate::publisher::PublishTarget;
use protocol::ServerEvent;
use tokio::sync::mpsc;

pub(crate) async fn set_publish_config(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    ssh_host: Option<String>,
    remote_base: String,
    domain: String,
) {
    let ssh_host = ssh_host
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string());
    let remote_base = if remote_base.trim().is_empty() {
        "~/lumineria".to_string()
    } else {
        remote_base.trim().to_string()
    };
    let domain = normalize_base_url(&domain);

    // El destino SSH publica en el web root estándar del VPS; el local usa
    // `--web-root`.
    let ssh_web_root = "/var/www/html";
    if let Some(host) = &ssh_host {
        if let Err(e) = crate::publisher::validate_ssh_target(host, &remote_base, ssh_web_root) {
            let _ = tx.send(ServerEvent::Error {
                message: format!("Configuración de publicación rechazada: {e}"),
            });
            return;
        }
    }

    let new_target = match &ssh_host {
        Some(host) => PublishTarget::Ssh {
            ssh_host: host.clone(),
            remote_base: remote_base.clone(),
            web_root: ssh_web_root.to_string(),
        },
        None => PublishTarget::LocalFs {
            base_path: expand_tilde(&remote_base),
            web_root: state.local_web_root.as_ref().clone(),
        },
    };

    *state.publish_target.write().await = new_target;
    *state.domain.write().await = domain.clone();

    let _ = tx.send(ServerEvent::Ack {
        ok: true,
        message: Some(format!(
            "✅ Configuración de publicación actualizada. Dominio: {domain}"
        )),
    });
}

pub(crate) async fn get_publish_config(state: &AppState, tx: &mpsc::UnboundedSender<ServerEvent>) {
    let domain = state.domain.read().await.clone();
    let (ssh_host, remote_base) = match &*state.publish_target.read().await {
        PublishTarget::Ssh {
            ssh_host,
            remote_base,
            ..
        } => (Some(ssh_host.clone()), remote_base.clone()),
        PublishTarget::LocalFs { base_path, .. } => (None, base_path.to_string_lossy().to_string()),
    };

    let _ = tx.send(ServerEvent::PublishConfig {
        ssh_host,
        remote_base,
        domain,
    });
}
