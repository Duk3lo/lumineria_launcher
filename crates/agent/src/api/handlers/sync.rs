//! Sincronización con lo publicado: automática y a petición.

use super::super::state::AppState;
use crate::published::{self, Options, Report};
use protocol::ServerEvent;
use std::time::Duration;
use tokio::sync::mpsc;

/// Margen para que un manager recién conectado renueve antes su sesión de GitHub.
const SETTLE: Duration = Duration::from_secs(5);
const EVERY: Duration = Duration::from_secs(120);
/// Origen de los avisos del propio agente: no es ninguna conexión.
const AGENT: u64 = u64::MAX;

/// `None` si no hay nada que contar.
pub(crate) fn event(report: Report) -> Option<ServerEvent> {
    let Report {
        changes, warnings, ..
    } = report;
    (!changes.is_empty() || !warnings.is_empty())
        .then_some(ServerEvent::Synced { changes, warnings })
}

async fn run(state: &AppState, restore: bool) -> Report {
    let _turn = published::lock().await;
    let target = state.publish_target.read().await.clone();
    let options = Options { own: None, restore };
    published::sync(&state.root, &state.busy, &target, options)
        .await
        .unwrap_or_else(|e| Report {
            warnings: vec![format!("No pude sincronizar con lo publicado: {e:#}")],
            ..Report::default()
        })
}

/// `asked`: pedida con el botón. Responde siempre y recupera los packs borrados aquí.
pub(crate) fn sync_published(
    state: &AppState,
    tx: &mpsc::UnboundedSender<ServerEvent>,
    asked: bool,
) {
    let (state, tx) = (state.clone(), tx.clone());
    tokio::spawn(async move {
        let up_to_date = ServerEvent::Synced {
            changes: vec![],
            warnings: vec![],
        };
        let news = event(run(&state, asked).await);
        if let Some(event) = news.or(asked.then_some(up_to_date)) {
            let _ = tx.send(event);
        }
    });
}

/// Trae lo publicado mientras haya algún manager conectado que pueda ver los avisos.
pub(crate) async fn watch(state: AppState) {
    let mut last = Vec::new();
    loop {
        if state.activity.receiver_count() == 0 {
            while state.activity.receiver_count() == 0 {
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            tokio::time::sleep(SETTLE).await;
        }
        let mut report = run(&state, false).await;
        // Un problema que sigue igual se avisa una sola vez.
        if report.warnings == last {
            report.warnings.clear();
        } else {
            last.clone_from(&report.warnings);
        }
        if let Some(event) = event(report) {
            let _ = state.activity.send((AGENT, event));
        }
        tokio::time::sleep(EVERY).await;
    }
}
