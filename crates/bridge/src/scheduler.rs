use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub(crate) const MAX_RETRY_AFTER_SECONDS: u64 = 7 * 24 * 60 * 60;

#[derive(Clone, PartialEq)]
pub struct Route {
    pub id: String,
    pub token: String,
    pub identity: Option<String>,
    /// Fingerprint only. Never pass a refresh token to the bridge.
    pub refresh_key: Option<String>,
    pub weight: i32,
    pub expires: Option<i64>,
}
#[derive(Clone, Hash, Eq, PartialEq)]
struct ActiveKey {
    id: String,
    grant: [u8; 32],
    identity: Option<String>,
    refresh_key: Option<String>,
}
impl From<&Route> for ActiveKey {
    fn from(route: &Route) -> Self {
        Self {
            id: route.id.clone(),
            grant: Sha256::digest(&route.token).into(),
            identity: route.identity.clone(),
            refresh_key: route.refresh_key.clone(),
        }
    }
}
#[derive(Default)]
struct State {
    routes: Vec<Route>,
    active: HashMap<ActiveKey, usize>,
    scores: HashMap<String, i64>,
    cooldown: HashMap<[u8; 32], Instant>,
    rejected: HashMap<[u8; 32], Instant>,
    sticky: HashMap<String, (String, Instant)>,
}
impl State {
    fn rejected_until(&self, token: &str, now: Instant) -> Option<Instant> {
        if self.rejected.is_empty() {
            return None;
        }
        self.rejected
            .get(&<[u8; 32]>::from(Sha256::digest(token)))
            .copied()
            .filter(|until| *until > now)
    }
    fn cooldown_until(&self, route: &Route) -> Option<Instant> {
        if self.cooldown.is_empty() {
            return None;
        }
        self.cooldown
            .get(&<[u8; 32]>::from(Sha256::digest(&route.token)))
            .copied()
    }
    fn active_for(&self, route: &Route) -> usize {
        if self.active.is_empty() {
            return 0;
        }
        let grant: [u8; 32] = Sha256::digest(&route.token).into();
        self.active
            .iter()
            .filter(|(key, _)| {
                key.id == route.id
                    || key.grant == grant
                    || (key.refresh_key.is_some() && key.refresh_key == route.refresh_key)
                    || (key.identity.is_some() && key.identity == route.identity)
            })
            .map(|(_, count)| *count)
            .sum()
    }
}
#[derive(Default, Clone)]
pub struct Pool(Arc<Mutex<State>>);
pub struct Lease {
    pub id: String,
    pub token: String,
    pool: Pool,
    key: ActiveKey,
}
impl Pool {
    pub fn replace(&self, routes: Vec<Route>) {
        let mut s = self.0.lock().unwrap();
        // Polling unchanged account files must not reset weighted scheduling.
        if s.routes == routes {
            return;
        }
        s.sticky
            .retain(|_, (id, _)| routes.iter().any(|r| r.id == *id));
        // Disabled accounts leave the pool. Keep only a fingerprint during cooldown.
        let now = Instant::now();
        s.cooldown.retain(|_, until| *until > now);
        s.routes = routes;
        s.scores.clear();
    }
    pub fn active(&self) -> usize {
        self.0.lock().unwrap().active.values().sum()
    }
    pub fn status(&self) -> HashMap<String, (usize, u64, bool)> {
        let s = self.0.lock().unwrap();
        let now = Instant::now();
        s.routes
            .iter()
            .map(|r| {
                let rejection = s.rejected_until(&r.token, now);
                (
                    r.id.clone(),
                    (
                        s.active_for(r),
                        s.cooldown_until(r).max(rejection).map_or(0, |until| {
                            until.saturating_duration_since(now).as_secs_f64().ceil() as u64
                        }),
                        rejection.is_some(),
                    ),
                )
            })
            .collect()
    }
    pub fn reserve(
        &self,
        session: Option<&str>,
        allowed: &[String],
        limit: usize,
    ) -> Result<Lease, u16> {
        self.reserve_except(session, allowed, limit, None)
    }
    pub(crate) fn reserve_except(
        &self,
        session: Option<&str>,
        allowed: &[String],
        limit: usize,
        excluded: Option<&str>,
    ) -> Result<Lease, u16> {
        let mut s = self.0.lock().unwrap();
        let now = Instant::now();
        let unix = chrono::Utc::now().timestamp();
        let session = session.filter(|v| !v.is_empty() && v.len() <= 256);
        s.sticky
            .retain(|_, (_, at)| now.duration_since(*at) < Duration::from_secs(1800));
        let mut error = 503u16;
        let candidates: Vec<_> = s
            .routes
            .iter()
            .filter(|r| {
                if excluded == Some(r.id.as_str())
                    || r.expires.is_some_and(|e| e <= unix)
                    || (!allowed.is_empty() && !allowed.contains(&r.id))
                {
                    return false;
                }
                if s.rejected_until(&r.token, now).is_some() {
                    if error == 503 {
                        error = 409;
                    }
                    return false;
                }
                error = 429;
                !s.cooldown_until(r).is_some_and(|until| until > now) && s.active_for(r) < limit
            })
            .cloned()
            .collect();
        let original = session
            .and_then(|key| s.sticky.get(key))
            .and_then(|(id, _)| candidates.iter().find(|r| r.id == *id));
        let r = if let Some(r) = original {
            r
        } else {
            let mut total = 0;
            let r = candidates
                .iter()
                .max_by_key(|r| {
                    let score = s.scores.entry(r.id.clone()).or_default();
                    *score += i64::from(r.weight);
                    total += i64::from(r.weight);
                    *score
                })
                .ok_or(error)?;
            *s.scores.get_mut(&r.id).unwrap() -= total;
            r
        };
        if let Some(key) = session {
            if s.sticky.len() >= 16384 && !s.sticky.contains_key(key) {
                if let Some(k) = s
                    .sticky
                    .iter()
                    .min_by_key(|(_, (_, t))| *t)
                    .map(|(k, _)| k.clone())
                {
                    s.sticky.remove(&k);
                }
            }
            s.sticky.insert(key.into(), (r.id.clone(), now));
        }
        let key = ActiveKey::from(r);
        *s.active.entry(key.clone()).or_default() += 1;
        Ok(Lease {
            id: r.id.clone(),
            token: r.token.clone(),
            pool: self.clone(),
            key,
        })
    }
}
impl Lease {
    pub(crate) fn reject(&self, retry: Option<u64>) {
        let mut state = self.pool.0.lock().unwrap();
        let now = Instant::now();
        state.rejected.retain(|_, until| *until > now);
        let seconds = retry
            .filter(|&n| n > 0)
            .unwrap_or(60)
            .min(MAX_RETRY_AFTER_SECONDS);
        let until = now + Duration::from_secs(seconds);
        state
            .rejected
            .entry(Sha256::digest(&self.token).into())
            .and_modify(|deadline| *deadline = (*deadline).max(until))
            .or_insert(until);
    }
    pub(crate) fn rejected(&self) -> bool {
        self.pool
            .0
            .lock()
            .unwrap()
            .rejected_until(&self.token, Instant::now())
            .is_some()
    }

    // A late response can cool only its own grant. Only reservation changes bindings.
    pub fn cool(&self, seconds: u64) {
        let mut s = self.pool.0.lock().unwrap();
        let now = Instant::now();
        let until = now + Duration::from_secs(seconds.clamp(1, MAX_RETRY_AFTER_SECONDS));
        s.cooldown.retain(|_, deadline| *deadline > now);
        s.cooldown
            .entry(Sha256::digest(&self.token).into())
            .and_modify(|deadline| *deadline = (*deadline).max(until))
            .or_insert(until);
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        let mut s = self.pool.0.lock().unwrap();
        if let Some(count) = s.active.get_mut(&self.key) {
            *count -= 1;
            if *count == 0 {
                s.active.remove(&self.key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_snapshot_preserves_round_robin_scores() {
        let pool = Pool::default();
        let routes = ["a", "b"].map(|id| Route {
            id: id.into(),
            token: id.into(),
            identity: None,
            refresh_key: None,
            weight: 1,
            expires: None,
        });
        pool.replace(routes.to_vec());
        let first = pool.reserve(None, &[], 1).unwrap().id.clone();
        pool.replace(routes.to_vec());
        assert_ne!(pool.reserve(None, &[], 1).unwrap().id, first);
    }
    #[test]
    fn rejection_follows_the_token_across_reloads_and_skips_its_sticky_route() {
        let pool = Pool::default();
        let route = |id: &str, token: &str| Route {
            id: id.into(),
            token: token.into(),
            identity: None,
            refresh_key: None,
            weight: 1,
            expires: None,
        };
        let first = route("one", "old");
        let second = route("two", "other");
        pool.replace(vec![first.clone(), second.clone()]);
        let allowed = ["one".to_string()];
        let lease = pool.reserve(Some("thread"), &allowed, 4).unwrap();
        let concurrent = pool.reserve(Some("thread"), &[], 4).unwrap();
        lease.reject(None);
        assert!(concurrent.rejected());
        assert!(pool.status()["one"].2);
        assert!((59..=60).contains(&pool.status()["one"].1));
        assert_eq!(pool.reserve(Some("thread"), &[], 4).unwrap().id, "two");
        pool.replace(vec![second.clone()]);
        pool.replace(vec![first, second]);
        assert_eq!(pool.reserve(None, &allowed, 4).err(), Some(409));
        pool.replace(vec![route("one", "new")]);
        lease.reject(None);
        assert!(!pool.status()["one"].2);
        assert_eq!(pool.reserve(None, &allowed, 4).unwrap().token, "new");
    }
}
