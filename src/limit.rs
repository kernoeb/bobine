//! Per-address rate limits: a token bucket for each client, kept in memory.

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, Ipv6Addr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::HeaderMap;

/// The most addresses one limiter tracks. Past it, the oldest entry goes,
/// so memory stays near a few MiB whatever the traffic.
pub const MAX_TRACKED: usize = 65_536;

/// Allows `rate` requests per `period` for each address, in bursts of up to `rate`.
pub struct Limiter {
    rate: f64,
    period: Duration,
    max_tracked: usize,
    state: Mutex<State>,
}

// Manual, so tracked client addresses never reach a log.
impl std::fmt::Debug for Limiter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Limiter")
            .field("rate", &self.rate)
            .field("period", &self.period)
            .field("max_tracked", &self.max_tracked)
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
struct State {
    buckets: HashMap<IpAddr, Bucket>,
    // Insertion order, for eviction. Each key appears once.
    order: VecDeque<IpAddr>,
}

struct Bucket {
    tokens: f64,
    last: Instant,
}

impl Limiter {
    /// A `rate` of 0 means no limit.
    #[must_use]
    pub fn new(rate: u32, period: Duration) -> Limiter {
        Limiter::with_capacity(rate, period, MAX_TRACKED)
    }

    #[must_use]
    pub fn with_capacity(rate: u32, period: Duration, max_tracked: usize) -> Limiter {
        Limiter {
            rate: f64::from(rate),
            period,
            max_tracked: max_tracked.max(1),
            state: Mutex::new(State::default()),
        }
    }

    /// Takes one token for `ip`.
    ///
    /// # Errors
    ///
    /// Returns `Err(seconds)` to wait when no token is left.
    pub fn check(&self, ip: IpAddr, now: Instant) -> Result<(), u64> {
        if self.rate == 0.0 {
            return Ok(());
        }
        let key = limit_key(ip);
        let period = self.period.as_secs_f64();
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let st = &mut *guard;
        if !st.buckets.contains_key(&key) {
            while st.buckets.len() >= self.max_tracked {
                let Some(old) = st.order.pop_front() else {
                    break;
                };
                st.buckets.remove(&old);
            }
            st.order.push_back(key);
        }
        let b = st.buckets.entry(key).or_insert(Bucket {
            tokens: self.rate,
            last: now,
        });
        let elapsed = now.saturating_duration_since(b.last).as_secs_f64();
        b.tokens = (b.tokens + elapsed * self.rate / period).min(self.rate);
        b.last = now;
        if b.tokens >= 1.0 {
            b.tokens -= 1.0;
            Ok(())
        } else {
            // The small margin keeps float noise from adding a second.
            let wait = (1.0 - b.tokens) * period / self.rate;
            let wait = Duration::try_from_secs_f64((wait - 1e-9).max(0.0)).unwrap_or(self.period);
            let secs = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
            Err(secs.max(1))
        }
    }

    #[cfg(test)]
    fn tracked(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .buckets
            .len()
    }
}

/// IPv4 addresses count one by one. IPv6 addresses count per /64, because
/// one client usually holds a whole /64.
#[must_use]
pub fn limit_key(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => {
            let bits = u128::from(v6) & !((1u128 << 64) - 1);
            IpAddr::V6(Ipv6Addr::from(bits))
        }
        IpAddr::V4(v4) => IpAddr::V4(v4),
    }
}

/// Finds the client address. With `trust_proxy` set to `n`, it is the `n`th
/// address from the right of `X-Forwarded-For`, since each trusted proxy adds
/// one. With 0, or when the header is short or malformed, it is the socket address.
#[must_use]
pub fn client_ip(peer: IpAddr, headers: &HeaderMap, trust_proxy: usize) -> IpAddr {
    if trust_proxy == 0 {
        return peer;
    }
    let mut seen = 0;
    // Several headers count as one list, in order.
    for value in headers.get_all("x-forwarded-for").iter().rev() {
        let Ok(value) = value.to_str() else {
            return peer;
        };
        for item in value.rsplit(',') {
            seen += 1;
            if seen == trust_proxy {
                return parse_forwarded(item.trim()).unwrap_or(peer);
            }
        }
    }
    peer
}

fn parse_forwarded(item: &str) -> Option<IpAddr> {
    if let Ok(ip) = item.parse::<IpAddr>() {
        return Some(ip);
    }
    // Some proxies add a port: `1.2.3.4:5678` or `[::1]:5678`.
    item.parse::<std::net::SocketAddr>().ok().map(|s| s.ip())
}

#[cfg(test)]
// Tests may panic: a failed unwrap is a failed test.
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn bucket_refills_over_time() {
        let l = Limiter::new(2, Duration::from_secs(60));
        let t0 = Instant::now();
        let a = ip("192.0.2.1");
        assert_eq!(l.check(a, t0), Ok(()));
        assert_eq!(l.check(a, t0), Ok(()));
        assert_eq!(l.check(a, t0), Err(30));
        // Another address has its own bucket.
        assert_eq!(l.check(ip("192.0.2.2"), t0), Ok(()));
        assert_eq!(l.check(a, t0 + Duration::from_secs(29)), Err(1));
        assert_eq!(l.check(a, t0 + Duration::from_secs(30)), Ok(()));
        assert!(l.check(a, t0 + Duration::from_secs(30)).is_err());
    }

    #[test]
    fn zero_rate_never_limits() {
        let l = Limiter::new(0, Duration::from_secs(60));
        let now = Instant::now();
        for _ in 0..1000 {
            assert_eq!(l.check(ip("192.0.2.1"), now), Ok(()));
        }
        assert_eq!(l.tracked(), 0);
    }

    #[test]
    fn tracked_addresses_are_bounded() {
        let l = Limiter::with_capacity(1, Duration::from_secs(3600), 3);
        let now = Instant::now();
        for i in 0..10u8 {
            assert_eq!(l.check(IpAddr::from([10, 0, 0, i]), now), Ok(()));
            assert!(l.tracked() <= 3);
        }
        // The newest stay tracked; the oldest were dropped and start fresh.
        assert!(l.check(IpAddr::from([10, 0, 0, 9]), now).is_err());
        assert_eq!(l.check(IpAddr::from([10, 0, 0, 0]), now), Ok(()));
    }

    #[test]
    fn ipv6_counts_per_64() {
        let l = Limiter::new(1, Duration::from_secs(60));
        let now = Instant::now();
        assert_eq!(l.check(ip("2001:db8:1:2::1"), now), Ok(()));
        assert!(l.check(ip("2001:db8:1:2:ffff::9"), now).is_err());
        assert_eq!(l.check(ip("2001:db8:1:3::1"), now), Ok(()));
        // An IPv4-mapped address counts as the IPv4 address.
        assert_eq!(limit_key(ip("::ffff:192.0.2.7")), ip("192.0.2.7"));
    }

    #[test]
    fn forwarded_for_is_read_from_the_right() {
        let peer = ip("10.0.0.1");
        let mut h = HeaderMap::new();
        h.insert(
            "x-forwarded-for",
            "203.0.113.9, 198.51.100.4".parse().unwrap(),
        );
        assert_eq!(client_ip(peer, &h, 0), peer);
        assert_eq!(client_ip(peer, &h, 1), ip("198.51.100.4"));
        assert_eq!(client_ip(peer, &h, 2), ip("203.0.113.9"));
        assert_eq!(client_ip(peer, &h, 3), peer);
        h.append("x-forwarded-for", "192.0.2.5".parse().unwrap());
        assert_eq!(client_ip(peer, &h, 1), ip("192.0.2.5"));
        assert_eq!(client_ip(peer, &h, 2), ip("198.51.100.4"));
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", "nonsense".parse().unwrap());
        assert_eq!(client_ip(peer, &h, 1), peer);
        h.insert("x-forwarded-for", "[2001:db8::1]:443".parse().unwrap());
        assert_eq!(client_ip(peer, &h, 1), ip("2001:db8::1"));
        assert_eq!(client_ip(peer, &HeaderMap::new(), 1), peer);
    }

    use proptest::prelude::*;

    // One `X-Forwarded-For` item: its text, and the address it should give.
    fn item() -> impl Strategy<Value = (String, Option<IpAddr>)> {
        let v4 = any::<[u8; 4]>().prop_map(IpAddr::from);
        let v6 = any::<[u8; 16]>().prop_map(IpAddr::from);
        let addr = prop_oneof![v4, v6];
        let port = any::<u16>();
        prop_oneof![
            addr.clone().prop_map(|a| (a.to_string(), Some(a))),
            (addr, port).prop_map(|(a, p)| (std::net::SocketAddr::new(a, p).to_string(), Some(a))),
            // No hex digit, colon or dot, so it never parses as an address.
            "[g-z ]{0,6}".prop_map(|s| (s, None)),
        ]
    }

    proptest! {
        #[test]
        fn client_ip_takes_the_nth_item_from_the_right(
            peer in any::<[u8; 4]>().prop_map(IpAddr::from),
            headers in prop::collection::vec(
                prop::collection::vec((item(), " {0,2}", " {0,2}"), 1..4),
                0..3,
            ),
            trust_proxy in 0usize..6,
        ) {
            let mut h = HeaderMap::new();
            let mut items = Vec::new();
            for header in &headers {
                let text: Vec<String> = header
                    .iter()
                    .map(|((s, _), before, after)| format!("{before}{s}{after}"))
                    .collect();
                h.append("x-forwarded-for", text.join(",").parse().unwrap());
                items.extend(header.iter().map(|((_, a), _, _)| *a));
            }
            let expected = match trust_proxy {
                0 => peer,
                n => items.iter().rev().nth(n - 1).copied().flatten().unwrap_or(peer),
            };
            prop_assert_eq!(client_ip(peer, &h, trust_proxy), expected);
        }
    }
}
