use super::super::state::AppState;
use crate::api::utils::{expand_tilde, normalize_base_url};
use crate::github;
use crate::publisher::PublishTarget;
use protocol::ServerEvent;
use tokio::sync::mpsc;

/// Lo que el manager manda al configurar la publicación.
pub(crate) struct PublishInput {
    pub(crate) ssh_host: Option<String>,
    pub(crate) remote_base: String,
    pub(crate) domain: String,
    pub(crate) github_repo: Option<String>,
    pub(crate) github_token: Option<String>,
}

fn reject(tx: &mpsc::UnboundedSender<ServerEvent>, message: String) {
    let _ = tx.send(ServerEvent::Error { message });
}

pub(crate) async fn set_publish_config(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    input: PublishInput,
) {
    let PublishInput {
        ssh_host,
        remote_base,
        domain,
        github_repo,
        github_token,
    } = input;
    let github_repo = github_repo
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty());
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

    // Token de GitHub: texto = guardar, "-" = olvidar, vacío/ausente = conservar el actual.
    match github_token.as_deref().map(str::trim) {
        Some("-") => github::clear_token(&state.root),
        Some(token) if !token.is_empty() => {
            if let Err(e) = github::save_token(&state.root, token) {
                return reject(tx, format!("No pude guardar el token de GitHub: {e}"));
            }
        }
        _ => {}
    }

    if let Some(repo) = &github_repo {
        if let Err(e) = github::validate_repo(repo) {
            return reject(tx, format!("Configuración de publicación rechazada: {e}"));
        }
        if ssh_host.is_some() {
            return reject(
                tx,
                "Elige un solo destino: GitHub Pages o un VPS por SSH (deja el host SSH vacío)."
                    .into(),
            );
        }
    }

    let new_target = match (&github_repo, &ssh_host) {
        (Some(repo), _) => match github::load_token(&state.root) {
            Some(token) => PublishTarget::Github {
                repo: repo.clone(),
                token,
                base_path: expand_tilde(&remote_base),
                web_root: state.local_web_root.as_ref().clone(),
            },
            None => {
                return reject(
                    tx,
                    "Falta el token de GitHub (permiso Contents: Read and write).".into(),
                )
            }
        },
        (None, Some(host)) => PublishTarget::Ssh {
            ssh_host: host.clone(),
            remote_base: remote_base.clone(),
            web_root: ssh_web_root.to_string(),
        },
        (None, None) => PublishTarget::LocalFs {
            base_path: expand_tilde(&remote_base),
            web_root: state.local_web_root.as_ref().clone(),
        },
    };

    *state.publish_target.write().await = new_target;
    *state.domain.write().await = domain.clone();

    let destination = match &github_repo {
        Some(repo) => format!(" GitHub Pages: {}.", github::pages_url(repo)),
        None => String::new(),
    };
    let _ = tx.send(ServerEvent::Ack {
        ok: true,
        message: Some(format!(
            "✅ Configuración de publicación actualizada.{destination} Dominio: {domain}"
        )),
    });
    if github_repo.is_some() {
        super::sync::sync_published(state, tx, false);
    }
}

/// Renueva el acceso de la sesión de GitHub que ya usa este agente.
pub(crate) async fn renew_github_token(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    token: &str,
) {
    match github::renew_token(&state.root, token) {
        Ok(true) => {
            if let PublishTarget::Github { token, .. } = &mut *state.publish_target.write().await {
                if let Some(saved) = github::load_token(&state.root) {
                    *token = saved;
                }
            }
        }
        Ok(false) => {}
        Err(e) => reject(tx, format!("No pude renovar el acceso a GitHub: {e:#}")),
    }
}

pub(crate) async fn get_publish_config(state: &AppState, tx: &mpsc::UnboundedSender<ServerEvent>) {
    let domain = state.domain.read().await.clone();
    let (ssh_host, remote_base, github_repo) = match &*state.publish_target.read().await {
        PublishTarget::Ssh {
            ssh_host,
            remote_base,
            ..
        } => (Some(ssh_host.clone()), remote_base.clone(), None),
        PublishTarget::LocalFs { base_path, .. } => {
            (None, base_path.to_string_lossy().to_string(), None)
        }
        PublishTarget::Github {
            repo, base_path, ..
        } => (
            None,
            base_path.to_string_lossy().to_string(),
            Some(repo.clone()),
        ),
    };

    let _ = tx.send(ServerEvent::PublishConfig {
        ssh_host,
        remote_base,
        domain,
        github_repo,
        github_token_set: github::load_token(&state.root).is_some(),
    });
}
