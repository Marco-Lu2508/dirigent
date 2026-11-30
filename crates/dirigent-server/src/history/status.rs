//! `HISTORY_STATUS`: per-source figures, cached per revision so that polling stays cheap.

use std::sync::{Mutex, PoisonError};

use dirigent_history::{HistoryService, SearchFilter};
use dirigent_protocol::api::{HistoryProgress, HistoryStatusResponse};
use dirigent_types::{AgentId, HistorySourceStatus};

use super::{HistoryHandle, SourceInfo};

/// Sessions per agent.
type Counts = Vec<(AgentId, u32)>;

/// Sessions per agent, valid for one revision.
#[derive(Default)]
pub(super) struct CountCache {
    cached: Mutex<Option<(u64, Counts)>>,
}

/// Page size when counting: the largest the catalog allows.
const PAGE: usize = 500;

fn count_agent(service: &HistoryService, agent: &AgentId) -> u32 {
    let filter = SearchFilter { agents: vec![agent.clone()], ..SearchFilter::default() };
    let mut total: u32 = 0;
    let mut after = None;
    while let Ok(page) = service.list(&filter, after.as_ref(), PAGE) {
        total = total.saturating_add(u32::try_from(page.entries.len()).unwrap_or(u32::MAX));
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    total
}

impl HistoryHandle {
    /// The status document. Blocking (it may count sessions); call it through `spawn_blocking`.
    pub(super) fn status_document(&self) -> HistoryStatusResponse {
        let Some(service) = self.service() else {
            let sources = self.sources.get().map_or(&[][..], Vec::as_slice);
            return HistoryStatusResponse {
                revision: 0,
                progress: None,
                sources: sources.iter().map(|info| source_status(info, 0, false, 0, None)).collect(),
                disabled: !self.enabled(),
            };
        };
        let status = service.status();
        let infos = self.sources.get().map_or(&[][..], Vec::as_slice);
        let mut cache = self.counts.cached.lock().unwrap_or_else(PoisonError::into_inner);
        if cache.as_ref().is_none_or(|(revision, _)| *revision != status.revision) {
            let counts = infos
                .iter()
                .map(|info| (info.agent_id.clone(), count_agent(service, &info.agent_id)))
                .collect();
            *cache = Some((status.revision, counts));
        }
        let counts = cache.as_ref().map_or(&[][..], |(_, counts)| counts.as_slice());
        let sources = infos
            .iter()
            .map(|info| {
                let sessions =
                    counts.iter().find(|(agent, _)| *agent == info.agent_id).map_or(0, |(_, n)| *n);
                let failed = status
                    .failed_by_agent
                    .iter()
                    .find(|(agent, _)| *agent == info.agent_id)
                    .map_or(0, |(_, n)| u32::try_from(*n).unwrap_or(u32::MAX));
                let scanned =
                    status.scanned_ms.iter().find(|(agent, _)| *agent == info.agent_id).map(|(_, at)| *at);
                source_status(info, sessions, !status.polled.contains(&info.agent_id), failed, scanned)
            })
            .collect();
        let total = u32::try_from(status.sessions).unwrap_or(u32::MAX);
        let pending = u32::try_from(status.pending).unwrap_or(u32::MAX).min(total);
        HistoryStatusResponse {
            revision: status.revision,
            progress: (pending > 0).then_some(HistoryProgress { done: total - pending, total }),
            sources,
            disabled: false,
        }
    }
}

fn source_status(
    info: &SourceInfo,
    sessions: u32,
    watching: bool,
    failed: u32,
    last_scan_ms: Option<i64>,
) -> HistorySourceStatus {
    HistorySourceStatus {
        agent_id: info.agent_id.clone(),
        roots: info.roots.clone(),
        sessions,
        failed,
        watching,
        last_scan_ms,
    }
}
