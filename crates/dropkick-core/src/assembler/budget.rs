//! Pass counters reset independently of build-wide caches and fatal failures.
use super::*;

#[derive(Default)]
pub(super) struct ResourceBudget {
    iterations: usize,
    emitted: usize,
    allocated: usize,
    value_bytes_at_start: usize,
    /// Memory used by the asset and modifier caches, which live as long as the build.
    cached_bytes: usize,
    /// A resource limit was hit; later passes would only hit it again.
    pub(super) fatal: bool,
}

impl ResourceBudget {
    pub(super) fn begin_pass(&mut self) {
        self.iterations = 0;
        self.emitted = 0;
        self.allocated = 0;
    }

    pub(super) fn new() -> Self {
        Self {
            value_bytes_at_start: live_value_bytes(),
            ..Self::default()
        }
    }

    pub(super) fn tick(&mut self) -> bool {
        self.iterations += 1;
        self.iterations <= MAX_PASS_ITERATIONS
    }

    pub(super) fn reserve_output(&mut self, bytes: usize) -> bool {
        self.emitted = self.emitted.saturating_add(bytes);
        self.emitted <= MAX_PASS_BYTES
    }

    pub(super) fn charge_pass(&mut self, bytes: usize) {
        self.allocated = self.allocated.saturating_add(bytes);
    }

    pub(super) fn release_pass(&mut self, bytes: usize) {
        self.allocated -= bytes;
    }

    pub(super) fn charge_cache(&mut self, bytes: usize) {
        self.cached_bytes = self.cached_bytes.saturating_add(bytes);
    }

    pub(super) fn exceeds_memory_limit(&self) -> bool {
        let values = live_value_bytes().saturating_sub(self.value_bytes_at_start);
        self.allocated
            .saturating_add(values)
            .saturating_add(self.cached_bytes)
            > MAX_MEMORY
    }
}
