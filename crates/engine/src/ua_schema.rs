//! UA browse demand for a single session. The caller supplies the visible
//! branch instances; dispatch, timeouts and read priority stay with Engine.
use std::time::{Duration, Instant};

const MAX_AGE: Duration = Duration::from_secs(30);
const MIN_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Target {
    Root,
    Branch(u64),
}

#[derive(Default)]
pub struct UaSchema {
    suspended: bool,
    require_root: bool,
    last_scan: Option<Instant>,
    root: Option<Instant>,
    // Sparse by stable tree instance, not by namespace or server NodeId.
    branches: Vec<(u64, Instant)>,
}

impl UaSchema {
    pub fn suspend(&mut self) {
        self.suspended = true;
    }

    pub fn resume(&mut self) {
        *self = Self {
            require_root: true,
            ..Self::default()
        };
    }

    pub fn suspended(&self) -> bool {
        self.suspended
    }

    fn timestamp(&self, target: Target) -> Option<Instant> {
        match target {
            Target::Root => self.root,
            Target::Branch(id) => self
                .branches
                .binary_search_by_key(&id, |(key, _)| *key)
                .ok()
                .and_then(|pos| self.branches.get(pos))
                .map(|(_, time)| *time),
        }
    }

    pub fn stale(&self, target: Target, now: Instant) -> bool {
        self.timestamp(target)
            .is_none_or(|t| now.saturating_duration_since(t) >= MAX_AGE)
    }

    /// Avoid scanning a large address space on every frame.
    pub fn scan_due(&self, now: Instant) -> bool {
        !self.suspended
            && self
                .last_scan
                .is_none_or(|t| now.saturating_duration_since(t) >= MIN_INTERVAL)
    }

    /// Prioritize the root after recovery, then the oldest visible demand.
    /// The initial root is requested by Connect, not by the fallback.
    pub fn next(&mut self, now: Instant, expanded: impl Iterator<Item = u64>) -> Option<Target> {
        if !self.scan_due(now) {
            return None;
        }
        self.last_scan = Some(now);
        if self.require_root {
            return self.stale(Target::Root, now).then_some(Target::Root);
        }
        self.root
            .map(|_| Target::Root)
            .into_iter()
            .chain(expanded.map(Target::Branch))
            .filter(|target| self.stale(*target, now))
            .min_by_key(|target| self.timestamp(*target))
    }

    /// Rate-limit retries even when the SDK rejects a browse. An explicit
    /// user refresh still bypasses this fallback interval.
    pub fn attempted(&mut self, target: Target, now: Instant) {
        match target {
            Target::Root => self.root = Some(now),
            Target::Branch(id) => match self.branches.binary_search_by_key(&id, |(key, _)| *key) {
                Ok(pos) => {
                    if let Some((_, time)) = self.branches.get_mut(pos) {
                        *time = now;
                    }
                }
                Err(pos) => self.branches.insert(pos, (id, now)),
            },
        }
    }

    pub fn received(&mut self, target: Target, now: Instant) {
        if target == Target::Root {
            self.require_root = false;
        }
        self.attempted(target, now);
    }

    pub fn forget(&mut self, removed: &mut [u64]) {
        if !removed.is_empty() {
            removed.sort_unstable();
            self.branches
                .retain(|(id, _)| removed.binary_search(id).is_err());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_needs_one_root_before_visible_branches() {
        let start = Instant::now();
        let mut schema = UaSchema::default();
        schema.received(Target::Root, start);
        schema.received(Target::Branch(7), start);
        schema.suspend();
        assert_eq!(schema.next(start + MAX_AGE, [7].into_iter()), None);
        schema.resume();
        assert_eq!(schema.next(start, [7].into_iter()), Some(Target::Root));
        schema.attempted(Target::Root, start);
        assert_eq!(schema.next(start + MIN_INTERVAL, [7].into_iter()), None);
        schema.received(Target::Root, start + MIN_INTERVAL);
        assert_eq!(
            schema.next(start + MIN_INTERVAL * 2, [7].into_iter()),
            Some(Target::Branch(7))
        );
    }

    #[test]
    fn oldest_visible_branch_wins_without_hammering_the_server() {
        let start = Instant::now();
        let mut schema = UaSchema::default();
        schema.received(Target::Root, start + MIN_INTERVAL);
        schema.received(Target::Branch(3), start);
        schema.received(Target::Branch(4), start + MIN_INTERVAL);
        assert_eq!(schema.next(start, [3, 4].into_iter()), None);
        assert_eq!(schema.next(start + MAX_AGE, [4].into_iter()), None);
        let now = start + MAX_AGE + MIN_INTERVAL;
        assert_eq!(
            schema.next(now, [4, 3].into_iter()),
            Some(Target::Branch(3))
        );
        schema.attempted(Target::Branch(3), now);
        assert_eq!(schema.next(now, [3, 4].into_iter()), None);
        assert_eq!(
            schema.next(now + MIN_INTERVAL, [3, 4].into_iter()),
            Some(Target::Root)
        );
        schema.forget(&mut [3]);
        assert!(schema.stale(Target::Branch(3), now));
    }
}
