//! Per-session hints for the existing Engine scheduler. The SDK owns the
//! subscription and the Engine's read permit remains the sole dispatch gate.
use super::{ItemKey, Protocol, SessionRuntime, constants};
use opclook_contract::model::{UaSubscriptionParameters, UpdateMode};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub(super) struct UaSchedule {
    snapshot: Arc<Vec<UaSubscriptionParameters>>,
    rates: OnceLock<Vec<(ItemKey, u64)>>,
    next_initial: Option<Instant>,
}

impl UaSchedule {
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn replace(&mut self, subscriptions: &[UaSubscriptionParameters]) {
        self.snapshot = Arc::new(subscriptions.to_vec());
        self.rates.take();
        self.invalidate_deadline();
    }

    pub(super) fn invalidate_deadline(&mut self) {
        self.next_initial = None;
    }

    fn revised_interval_for(&self, key: ItemKey) -> Option<u64> {
        // Do not pay for sorting on sessions with no initial waiters. Numeric
        // handles can be sparse, so never use their values as Vec offsets.
        let rates = self.rates.get_or_init(|| {
            let mut rows = Vec::new();
            for sub in self.snapshot.iter() {
                let Some(revised) = sub.revised.as_ref().filter(|r| r.valid) else {
                    continue;
                };
                if sub.items.len()
                    > constants::MAX_ITEM_KEYS_PER_CONNECTION.saturating_sub(rows.len())
                    || rows.try_reserve(sub.items.len()).is_err()
                {
                    // Unknown rates force a fresh read for the whole batch.
                    return Vec::new();
                }
                rows.extend(
                    sub.items
                        .iter()
                        .map(|item| (item.key, revised.publishing_ms)),
                );
            }
            // Stable ordering preserves the first valid match of the SDK walk.
            rows.sort_by_key(|row| row.0);
            rows.dedup_by_key(|row| row.0);
            rows
        });
        let index = rates.binary_search_by_key(&key, |row| row.0).ok()?;
        rates.get(index).map(|row| row.1)
    }

    pub(super) fn cache_age(&self, keys: &[ItemKey]) -> Option<u64> {
        let (first, rest) = keys.split_first()?;
        rest.iter()
            .try_fold(self.revised_interval_for(*first)?, |min, key| {
                Some(min.min(self.revised_interval_for(*key)?))
            })
    }
}

impl SessionRuntime {
    /// Immutable SDK parameters for the current connection epoch, shared with the UI.
    pub fn ua_subscriptions(&self) -> Arc<Vec<UaSubscriptionParameters>> {
        Arc::clone(&self.ua_schedule.snapshot)
    }

    fn initial_due(
        &self,
        key: ItemKey,
        since: Instant,
        now: Instant,
        fallback: Option<Duration>,
        next: &mut Option<Instant>,
    ) -> bool {
        if self.recovery_blocked.contains(&key) {
            return false;
        }
        let wait_for_push = match self.endpoint.acquisition.as_ref() {
            Some(config) => config.update_mode == UpdateMode::Subscription,
            None => {
                !self.force_poll
                    && self.endpoint.protocol == Protocol::OpcUa
                    && !self.items.get(&key).copied().unwrap_or(false)
            }
        };
        if !wait_for_push {
            return true;
        }
        let grace = self
            .ua_schedule
            .revised_interval_for(key)
            .map(Duration::from_millis)
            .or_else(|| {
                self.endpoint
                    .acquisition
                    .as_ref()
                    .map(|c| Duration::from_millis(c.interval_ms))
            })
            .or(fallback);
        let Some(grace) = grace else {
            return true;
        };
        if now.saturating_duration_since(since) >= grace {
            return true;
        }
        if let Some(at) = since.checked_add(grace) {
            *next = Some(next.map_or(at, |t| t.min(at)));
        }
        false
    }

    fn check_initial_at(&self, now: Instant) -> bool {
        !self.pending_initial.is_empty() && self.ua_schedule.next_initial.is_none_or(|at| now >= at)
    }

    pub(super) fn has_due_initial(&self, now: Instant) -> bool {
        self.check_initial_at(now)
            && self.pending_initial.iter().any(|(&key, &since)| {
                self.initial_due(key, since, now, self.last_due_interval, &mut None)
            })
    }

    // Removing a key can cause one harmless early wake. Only explicit UA
    // subscriptions have a stable grace interval between SDK snapshot changes.
    pub(super) fn initial_keys(
        &mut self,
        now: Instant,
        interval: Duration,
        cache_deadline: bool,
    ) -> Vec<ItemKey> {
        if !self.check_initial_at(now) {
            return Vec::new();
        }
        let mut next = None;
        let due = self
            .pending_initial
            .iter()
            .filter_map(|(&key, &since)| {
                self.initial_due(key, since, now, Some(interval), &mut next)
                    .then_some(key)
            })
            .collect();
        self.ua_schedule.next_initial = if cache_deadline { next } else { None };
        due
    }
}
