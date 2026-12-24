pub const HISTORY_PAGE_SIZE: usize = 50;

#[derive(Debug, Default)]
pub(crate) struct HistoryPagination {
    generation: u64,
    request_sequence: u64,
    pub(crate) loading: bool,
    pub(crate) has_more: bool,
    pub(crate) error: bool,
    pub(crate) oldest_id: Option<i64>,
    pub(crate) pending_extra: Option<String>,
}

impl HistoryPagination {
    pub(crate) fn begin_initial(&mut self, chat_id: i64) -> String {
        self.generation = self.generation.wrapping_add(1);
        self.loading = true;
        self.has_more = true;
        self.error = false;
        self.oldest_id = None;
        let extra = format!("history:{chat_id}:{}", self.generation);
        self.pending_extra = Some(extra.clone());
        extra
    }

    pub(crate) fn begin_older(&mut self, chat_id: i64) -> Option<(String, i64)> {
        if self.loading || !self.has_more {
            return None;
        }
        let oldest_id = self.oldest_id?;
        self.request_sequence = self.request_sequence.wrapping_add(1);
        self.loading = true;
        self.error = false;
        let extra = format!(
            "history_more:{chat_id}:{}:{}",
            self.generation, self.request_sequence
        );
        self.pending_extra = Some(extra.clone());
        Some((extra, oldest_id))
    }

    pub(crate) fn finish_page(
        &mut self,
        extra: &str,
        page_len: usize,
        page_oldest_id: Option<i64>,
    ) -> bool {
        if self.pending_extra.as_deref() != Some(extra) {
            return false;
        }
        self.pending_extra = None;
        self.loading = false;
        self.error = false;
        let cursor_advanced = match (self.oldest_id, page_oldest_id) {
            (None, Some(_)) => true,
            (Some(oldest), Some(page_oldest)) => page_oldest < oldest,
            _ => false,
        };
        if let Some(page_oldest) = page_oldest_id {
            self.oldest_id = Some(
                self.oldest_id
                    .map_or(page_oldest, |oldest| oldest.min(page_oldest)),
            );
        }
        self.has_more = page_len >= HISTORY_PAGE_SIZE && cursor_advanced;
        true
    }

    pub(crate) fn fail_request(&mut self, extra: &str) -> bool {
        if self.pending_extra.as_deref() != Some(extra) {
            return false;
        }
        self.pending_extra = None;
        self.loading = false;
        self.error = true;
        true
    }

    pub(crate) fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.loading = false;
        self.has_more = false;
        self.error = false;
        self.oldest_id = None;
        self.pending_extra = None;
    }
}
