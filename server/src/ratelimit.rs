//! In-memory sliding-window and daily character quota limiter.
//!
//! Protects the VPS from abuse while keeping the service zero-config for all
//! LightFrame instances worldwide:
//! - Priority tier (`Authorization: Bearer <token>` matching `LINGOJET_PRIORITY_TOKENS`):
//!   high ceiling for managed sites / Hub.
//! - Free tier (keyed by `X-LightFrame-Site` + client IP, or client IP alone):
//!   generous per-site daily character quota + per-minute burst limit + global daily cap.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug)]
pub struct LimitsConfig {
    pub priority_tokens: Vec<String>,
    pub free_rpm: usize,
    pub free_daily_chars: u64,
    pub priority_rpm: usize,
    pub priority_daily_chars: u64,
    pub global_daily_chars: u64,
}

impl Default for LimitsConfig {
    fn default() -> Self {
        Self {
            priority_tokens: Vec::new(),
            free_rpm: 60,
            free_daily_chars: 200_000,
            priority_rpm: 300,
            priority_daily_chars: 5_000_000,
            global_daily_chars: 5_000_000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Free,
    Priority,
}

impl Tier {
    pub fn as_str(self) -> &'static str {
        match self {
            Tier::Free => "free",
            Tier::Priority => "priority",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct RateLimitHit {
    pub retry_after_secs: u64,
    pub reason: &'static str,
}

struct Bucket {
    recent: VecDeque<Instant>,
    day: u64,
    daily_chars: u64,
}

struct State {
    buckets: HashMap<String, Bucket>,
    global_day: u64,
    global_chars: u64,
}

pub struct RateLimiter {
    config: LimitsConfig,
    state: Mutex<State>,
}

fn utc_day_number() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs()
        / 86_400
}

fn seconds_until_next_utc_day() -> u64 {
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs();
    86_400 - (now_secs % 86_400)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

impl RateLimiter {
    pub fn new(config: LimitsConfig) -> Self {
        Self {
            config,
            state: Mutex::new(State {
                buckets: HashMap::new(),
                global_day: utc_day_number(),
                global_chars: 0,
            }),
        }
    }

    pub fn classify_token(&self, bearer: Option<&str>) -> Tier {
        if let Some(token) = bearer {
            for expected in &self.config.priority_tokens {
                if !expected.is_empty() && constant_time_eq(token.as_bytes(), expected.as_bytes()) {
                    return Tier::Priority;
                }
            }
        }
        Tier::Free
    }

    /// Check and reserve quota for `key` (`tier`) consuming `chars` characters.
    pub fn check_and_consume(&self, key: &str, tier: Tier, chars: u64) -> Result<(), RateLimitHit> {
        let now = Instant::now();
        let today = utc_day_number();
        let window = Duration::from_secs(60);

        let (rpm_limit, daily_limit) = match tier {
            Tier::Priority => (self.config.priority_rpm, self.config.priority_daily_chars),
            Tier::Free => (self.config.free_rpm, self.config.free_daily_chars),
        };

        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());

        // Reset global daily counter at UTC midnight and prune stale buckets.
        if guard.global_day != today {
            guard.global_day = today;
            guard.global_chars = 0;
            guard.buckets.retain(|_, b| b.day == today);
        }

        if tier == Tier::Free
            && guard.global_chars.saturating_add(chars) > self.config.global_daily_chars
        {
            return Err(RateLimitHit {
                retry_after_secs: seconds_until_next_utc_day(),
                reason: "global daily quota reached",
            });
        }

        // Prevent unbounded bucket growth under IP spray attacks.
        if guard.buckets.len() > 20_000 && !guard.buckets.contains_key(key) {
            guard.buckets.retain(|_, b| {
                b.recent
                    .back()
                    .is_some_and(|t| now.duration_since(*t) < window)
            });
        }

        let bucket = guard
            .buckets
            .entry(key.to_string())
            .or_insert_with(|| Bucket {
                recent: VecDeque::new(),
                day: today,
                daily_chars: 0,
            });

        if bucket.day != today {
            bucket.day = today;
            bucket.daily_chars = 0;
        }

        while let Some(&front) = bucket.recent.front() {
            if now.duration_since(front) >= window {
                bucket.recent.pop_front();
            } else {
                break;
            }
        }

        if bucket.recent.len() >= rpm_limit {
            let oldest = bucket.recent.front().copied().unwrap_or(now);
            let wait = window
                .saturating_sub(now.duration_since(oldest))
                .as_secs()
                .max(1);
            return Err(RateLimitHit {
                retry_after_secs: wait,
                reason: "per-minute rate limit exceeded",
            });
        }

        if bucket.daily_chars.saturating_add(chars) > daily_limit {
            return Err(RateLimitHit {
                retry_after_secs: seconds_until_next_utc_day(),
                reason: "daily character quota exceeded",
            });
        }

        bucket.recent.push_back(now);
        bucket.daily_chars = bucket.daily_chars.saturating_add(chars);
        if tier == Tier::Free {
            guard.global_chars = guard.global_chars.saturating_add(chars);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_rpm_and_daily_quota() {
        let limiter = RateLimiter::new(LimitsConfig {
            priority_tokens: vec!["secret-token".to_string()],
            free_rpm: 2,
            free_daily_chars: 100,
            priority_rpm: 10,
            priority_daily_chars: 1000,
            global_daily_chars: 1000,
        });

        assert_eq!(limiter.classify_token(Some("secret-token")), Tier::Priority);
        assert_eq!(limiter.classify_token(Some("wrong")), Tier::Free);
        assert_eq!(limiter.classify_token(None), Tier::Free);

        assert!(limiter.check_and_consume("site-a", Tier::Free, 40).is_ok());
        assert!(limiter.check_and_consume("site-a", Tier::Free, 40).is_ok());
        // 3rd request in 60s hits RPM.
        let hit = limiter
            .check_and_consume("site-a", Tier::Free, 10)
            .unwrap_err();
        assert_eq!(hit.reason, "per-minute rate limit exceeded");

        // Daily quota hit on another key.
        assert!(limiter.check_and_consume("site-b", Tier::Free, 80).is_ok());
        let daily_hit = limiter
            .check_and_consume("site-b", Tier::Free, 30)
            .unwrap_err();
        assert_eq!(daily_hit.reason, "daily character quota exceeded");

        // Priority token is unaffected.
        assert!(limiter
            .check_and_consume("prio", Tier::Priority, 500)
            .is_ok());
    }
}
