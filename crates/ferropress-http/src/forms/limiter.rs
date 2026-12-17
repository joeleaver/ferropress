//! How often one client may post one form (`docs/design/forms.md`, 2.3): two token buckets
//! per (client, form), one refilled over a minute and one over an hour, and one per form
//! when its owner set a limit for everyone together.
//!
//! All of it is in this process's memory, so each server of a site counts on its own. A
//! client is known by a keyed hash of its address ([`ClientHash`]). The memory is bounded:
//! at most [`MAX_BUCKETS`] entries, the least recently used dropped first.

use std::collections::HashMap;
use std::time::Instant;

use ferropress_auth::form_keys::ClientHash;
use ferropress_core::forms::RateOverrides;
use ferropress_core::value::ObjectId;
use parking_lot::Mutex;

/// Posts one client may make to one form a minute, unless the form says otherwise.
pub(super) const PER_MINUTE: u32 = 10;
/// Posts one client may make to one form an hour, unless the form says otherwise.
pub(super) const PER_HOUR: u32 = 60;
/// The most entries kept: a few megabytes.
const MAX_BUCKETS: usize = 50_000;

const MINUTE_MS: f64 = 60_000.0;
const HOUR_MS: f64 = 3_600_000.0;

/// A form's limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Limits {
    per_minute: u32,
    per_hour: u32,
    form_per_minute: Option<u32>,
}

impl Limits {
    /// The server's limits, with what the form's `antispam.rate` sets in their place.
    pub(super) fn of(rate: Option<RateOverrides>) -> Self {
        let rate = rate.unwrap_or_default();
        Self {
            per_minute: rate.per_minute.unwrap_or(PER_MINUTE),
            per_hour: rate.per_hour.unwrap_or(PER_HOUR),
            form_per_minute: rate.form_per_minute,
        }
    }

    /// What a post of `form` by `client` counts against, with each one's limits a minute and
    /// an hour. Everyone together has no hourly limit: one that can't be reached.
    fn due(self, form: ObjectId, client: ClientHash) -> impl Iterator<Item = (Key, u32, u32)> {
        let one = ((form, Some(client)), self.per_minute, self.per_hour);
        let all = self
            .form_per_minute
            .map(|per_minute| ((form, None), per_minute, u32::MAX));
        std::iter::once(one).chain(all)
    }
}

/// A post that was counted, for [`RateLimiter::give_back`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Taken {
    form: ObjectId,
    client: ClientHash,
    limits: Limits,
    at: u64,
}

/// Who a bucket counts: one client on one form, or everyone on it.
type Key = (ObjectId, Option<ClientHash>);

/// How much of a key's allowance is used. Each amount shrinks as time passes, by the limit
/// over its period, so an untouched entry is worth nothing after an hour.
#[derive(Debug, Clone, Copy)]
struct Used {
    minute: f64,
    hour: f64,
    /// When the amounts were brought up to date, in milliseconds on the limiter's clock.
    at: u64,
}

impl Used {
    fn aged(self, per_minute: u32, per_hour: u32, now: u64) -> Self {
        let elapsed = now.saturating_sub(self.at) as f64;
        Self {
            minute: (self.minute - elapsed * f64::from(per_minute) / MINUTE_MS).max(0.0),
            hour: (self.hour - elapsed * f64::from(per_hour) / HOUR_MS).max(0.0),
            at: now,
        }
    }

    /// Milliseconds until one more fits; 0 when it does now.
    fn wait(&self, per_minute: u32, per_hour: u32) -> f64 {
        let over = |used: f64, limit: u32, period: f64| {
            let limit = f64::from(limit);
            ((used + 1.0 - limit) * period / limit).max(0.0)
        };
        over(self.minute, per_minute, MINUTE_MS).max(over(self.hour, per_hour, HOUR_MS))
    }
}

/// The limiter. One per server, shared by every request.
pub(super) struct RateLimiter {
    used: Mutex<HashMap<Key, Used>>,
    started: Instant,
    capacity: usize,
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::with_capacity(MAX_BUCKETS)
    }
}

impl RateLimiter {
    fn with_capacity(capacity: usize) -> Self {
        Self {
            used: Mutex::new(HashMap::new()),
            started: Instant::now(),
            capacity,
        }
    }

    /// Count one post of `form` by `client`, or refuse it with how many seconds to wait. A
    /// refused post counts for nothing, so trying again never makes the wait longer.
    pub(super) fn take(
        &self,
        form: ObjectId,
        client: ClientHash,
        limits: Limits,
    ) -> Result<Taken, u64> {
        self.take_at(form, client, limits, self.now())
    }

    /// Give back a post [`take`](Self::take) counted: it was answered invalid, and a
    /// visitor correcting a mistake is never limited.
    pub(super) fn give_back(&self, taken: Taken) {
        self.give_back_at(taken, self.now());
    }

    /// What has refilled since the post was counted came back by itself, so only the rest is
    /// given: holding posts open and failing them later must not add to the allowance.
    fn give_back_at(&self, taken: Taken, now: u64) {
        let mut used = self.used.lock();
        for (key, per_minute, per_hour) in taken.limits.due(taken.form, taken.client) {
            if let Some(used) = used.get_mut(&key) {
                let one = Used {
                    minute: 1.0,
                    hour: 1.0,
                    at: taken.at,
                };
                let left = one.aged(per_minute, per_hour, now);
                let aged = used.aged(per_minute, per_hour, now);
                *used = Used {
                    minute: (aged.minute - left.minute).max(0.0),
                    hour: (aged.hour - left.hour).max(0.0),
                    at: now,
                };
            }
        }
    }

    fn now(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn take_at(
        &self,
        form: ObjectId,
        client: ClientHash,
        limits: Limits,
        now: u64,
    ) -> Result<Taken, u64> {
        let mut used = self.used.lock();
        let mut next = Vec::with_capacity(2);
        let mut wait = 0.0_f64;
        for (key, per_minute, per_hour) in limits.due(form, client) {
            let current = used.get(&key).copied().unwrap_or(Used {
                minute: 0.0,
                hour: 0.0,
                at: now,
            });
            let aged = current.aged(per_minute, per_hour, now);
            wait = wait.max(aged.wait(per_minute, per_hour));
            next.push((key, aged));
        }
        // In whole milliseconds, so a rounding error is neither a wait nor a second more.
        let wait = wait.floor();
        if wait > 0.0 {
            return Err((wait / 1_000.0).ceil() as u64);
        }
        for (key, aged) in next {
            if !used.contains_key(&key) && used.len() >= self.capacity {
                make_room(&mut used, self.capacity, now);
            }
            used.insert(
                key,
                Used {
                    minute: aged.minute + 1.0,
                    hour: aged.hour + 1.0,
                    at: now,
                },
            );
        }
        Ok(Taken {
            form,
            client,
            limits,
            at: now,
        })
    }
}

/// Drop every entry worth nothing (unused for an hour), and when that leaves the map more
/// than seven eighths full, the least recently used down to there: each call makes room for
/// many, so a flood of addresses doesn't pay for a pass over the map every time.
fn make_room(used: &mut HashMap<Key, Used>, capacity: usize, now: u64) {
    used.retain(|_, u| (now.saturating_sub(u.at) as f64) < HOUR_MS);
    let keep = capacity - capacity.div_ceil(8);
    if used.len() <= keep {
        return;
    }
    let drop = used.len() - keep;
    let mut by_age: Vec<(u64, Key)> = used.iter().map(|(key, u)| (u.at, *key)).collect();
    by_age.select_nth_unstable_by_key(drop - 1, |(at, _)| *at);
    for (_, key) in &by_age[..drop] {
        used.remove(key);
    }
}

#[cfg(test)]
mod tests {
    use ferropress_auth::SigningKey;
    use ferropress_auth::form_keys::client_hash;

    use super::*;

    const FORM: ObjectId = ObjectId(1);
    const MINUTE: u64 = 60_000;

    fn client(n: u32) -> ClientHash {
        client_hash(
            &SigningKey::derive_from_secret("test"),
            std::net::IpAddr::V4(n.into()),
        )
    }

    fn limits(per_minute: u32, per_hour: u32, form_per_minute: Option<u32>) -> Limits {
        Limits {
            per_minute,
            per_hour,
            form_per_minute,
        }
    }

    #[test]
    fn a_forms_own_limits_replace_the_servers_one_by_one() {
        assert_eq!(Limits::of(None), limits(10, 60, None));
        let rate = RateOverrides {
            per_hour: Some(5),
            form_per_minute: Some(100),
            ..RateOverrides::default()
        };
        assert_eq!(Limits::of(Some(rate)), limits(10, 5, Some(100)));
    }

    #[test]
    fn the_minute_limit_refills_over_a_minute() {
        let limiter = RateLimiter::default();
        let take = |now| limiter.take_at(FORM, client(1), limits(10, 1_000, None), now);
        for _ in 0..10 {
            assert!(take(0).is_ok());
        }
        // A tenth of a minute per post, and asking again doesn't push it back.
        assert_eq!(take(0), Err(6));
        assert_eq!(take(1_000), Err(5));
        assert!(take(6_000).is_ok());
        assert_eq!(take(6_000), Err(6));
    }

    #[test]
    fn the_hour_limit_holds_under_a_slow_stream() {
        let limiter = RateLimiter::default();
        let mut taken = 0;
        // One every 10 seconds for an hour never trips the minute limit.
        for i in 0..360 {
            if limiter
                .take_at(FORM, client(1), limits(10, 60, None), i * 10_000)
                .is_ok()
            {
                taken += 1;
            }
        }
        // The bucket's 60, and what refilled meanwhile.
        assert!((60..=120).contains(&taken), "{taken}");
    }

    #[test]
    fn clients_and_forms_are_counted_apart() {
        let limiter = RateLimiter::default();
        let one = limits(1, 60, None);
        assert!(limiter.take_at(FORM, client(1), one, 0).is_ok());
        assert!(limiter.take_at(FORM, client(1), one, 0).is_err());
        assert!(limiter.take_at(FORM, client(2), one, 0).is_ok());
        assert!(limiter.take_at(ObjectId(2), client(1), one, 0).is_ok());
    }

    #[test]
    fn a_forms_own_total_counts_everyone() {
        let limiter = RateLimiter::default();
        let total = limits(10, 60, Some(2));
        assert!(limiter.take_at(FORM, client(1), total, 0).is_ok());
        assert!(limiter.take_at(FORM, client(2), total, 0).is_ok());
        assert_eq!(limiter.take_at(FORM, client(3), total, 0), Err(30));
        assert!(limiter.take_at(FORM, client(3), total, MINUTE).is_ok());
    }

    #[test]
    fn a_post_given_back_was_never_counted() {
        let limiter = RateLimiter::default();
        let one = limits(1, 1, Some(1));
        for _ in 0..20 {
            let taken = limiter.take_at(FORM, client(1), one, 0).expect("allowed");
            limiter.give_back_at(taken, 0);
        }
    }

    /// Ten posts held open for a minute have refilled by then: failing them afterwards
    /// doesn't buy ten more.
    #[test]
    fn a_post_given_back_late_gives_only_what_has_not_refilled() {
        let limiter = RateLimiter::default();
        let ten = limits(10, 1_000, None);
        let take = |now| limiter.take_at(FORM, client(1), ten, now);
        let held: Vec<_> = (0..10).map(|_| take(0).expect("allowed")).collect();
        for _ in 0..10 {
            take(MINUTE).expect("refilled");
        }
        for taken in held {
            limiter.give_back_at(taken, MINUTE);
        }
        assert!(take(MINUTE).is_err());
    }

    #[test]
    fn memory_is_bounded_and_the_recent_are_kept() {
        let limiter = RateLimiter::with_capacity(800);
        let one = limits(1, 60, None);
        // The busy client is seen throughout a flood of ten times the capacity.
        for n in 0..8_000_u32 {
            let now = u64::from(n);
            limiter.take_at(FORM, client(n + 10), one, now).unwrap();
            let _ = limiter.take_at(ObjectId(2), client(1), limits(60_000, 60_000, None), now);
            assert!(limiter.used.lock().len() <= 800);
        }
        assert!(limiter.take_at(FORM, client(8_009), one, 8_000).is_err());
        let busy = limiter.used.lock()[&(ObjectId(2), Some(client(1)))];
        assert!(busy.hour > 7_000.0, "{busy:?}");
        // After an hour nothing is worth keeping.
        make_room(&mut limiter.used.lock(), 800, 8_000 + 3_600_000);
        assert!(limiter.used.lock().is_empty());
    }
}
