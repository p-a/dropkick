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
    /// Memory used by what a trial records: printed lines and copies of line tables.
    trial_bytes: usize,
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

    /// How many times `tick` will still succeed.
    pub(super) fn iterations_left(&self) -> usize {
        MAX_PASS_ITERATIONS.saturating_sub(self.iterations)
    }

    pub(super) fn add_iterations(&mut self, count: usize) {
        self.iterations += count;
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

    pub(super) fn charge_trial(&mut self, bytes: usize) {
        self.trial_bytes = self.trial_bytes.saturating_add(bytes);
    }

    pub(super) fn has_trial(&self) -> bool {
        self.trial_bytes > 0
    }

    pub(super) fn keep_trial(&mut self) {
        self.charge_cache(self.trial_bytes);
        self.trial_bytes = 0;
    }

    pub(super) fn discard_trial(&mut self) {
        self.trial_bytes = 0;
    }

    pub(super) fn exceeds_memory_limit(&self) -> bool {
        !self.has_memory_for(0)
    }

    pub(super) fn has_memory_for(&self, bytes: usize) -> bool {
        let values = live_value_bytes().saturating_sub(self.value_bytes_at_start);
        self.allocated
            .saturating_add(values)
            .saturating_add(self.cached_bytes)
            .saturating_add(self.trial_bytes)
            .saturating_add(bytes)
            <= MAX_MEMORY
    }
}
