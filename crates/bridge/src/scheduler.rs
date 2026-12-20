use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub(crate) const MAX_RETRY_AFTER_SECONDS: u64 = 7 * 24 * 60 * 60;

#[derive(Clone)]
pub struct Route {
    pub id: String,
    pub token: String,
    pub weight: i32,
    pub expires: Option<i64>,
}
#[derive(Default)]
struct State {
    routes: Vec<Route>,
    active: HashMap<String, usize>,
    scores: HashMap<String, i64>,
    cooldown: HashMap<String, HashMap<[u8; 32], Instant>>,
    rejected: HashSet<[u8; 32]>,
    sticky: HashMap<String, (String, Instant)>,
}
impl State {
    fn rejected(&self, token: &str) -> bool {
        !self.rejected.is_empty()
            && self
                .rejected
                .contains(&<[u8; 32]>::from(Sha256::digest(token)))
    }
    fn cooldown_until(&self, route: &Route) -> Option<Instant> {
        let grants = self.cooldown.get(&route.id)?;
        let grant: [u8; 32] = Sha256::digest(&route.token).into();
        grants.get(&grant).copied()
    }
}
#[derive(Default, Clone)]
pub struct Pool(Arc<Mutex<State>>);
pub struct Lease {
    pub id: String,
    pub token: String,
    pool: Pool,
}
impl Pool {
    pub fn replace(&self, routes: Vec<Route>) {
        let mut s = self.0.lock().unwrap();
        s.sticky
            .retain(|_, (id, _)| routes.iter().any(|r| r.id == *id));
        // Disabled accounts leave the pool. Keep only a fingerprint during cooldown.
        let now = Instant::now();
        s.cooldown.retain(|id, grants| {
            let current = routes
                .iter()
                .find(|r| r.id == *id)
                .map(|r| <[u8; 32]>::from(Sha256::digest(&r.token)));
            grants
                .retain(|grant, until| *until > now && current.as_ref().is_none_or(|g| g == grant));
            !grants.is_empty()
        });
        s.routes = routes;
        s.scores.clear();
    }
    pub fn active(&self) -> usize {
        self.0.lock().unwrap().active.values().sum()
    }
    pub fn status(&self) -> HashMap<String, (usize, u64, bool)> {
        let s = self.0.lock().unwrap();
        s.routes
            .iter()
            .map(|r| {
                (
                    r.id.clone(),
                    (
                        s.active.get(&r.id).copied().unwrap_or(0),
                        s.cooldown_until(r).map_or(0, |until| {
                            until
                                .saturating_duration_since(Instant::now())
                                .as_secs_f64()
                                .ceil() as u64
                        }),
                        s.rejected(&r.token),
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
                if s.rejected(&r.token) {
                    if error == 503 {
                        error = 409;
                    }
                    return false;
                }
                error = 429;
                !s.cooldown_until(r).is_some_and(|until| until > now)
                    && s.active.get(&r.id).copied().unwrap_or(0) < limit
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
        *s.active.entry(r.id.clone()).or_default() += 1;
        Ok(Lease {
            id: r.id.clone(),
            token: r.token.clone(),
            pool: self.clone(),
        })
    }
}
impl Lease {
    pub(crate) fn reject(&self) {
        self.pool
            .0
            .lock()
            .unwrap()
            .rejected
            .insert(Sha256::digest(&self.token).into());
    }
    pub(crate) fn rejected(&self) -> bool {
        self.pool.0.lock().unwrap().rejected(&self.token)
    }

    // A late response can cool only its own grant. Only reservation changes bindings.
    pub fn cool(&self, seconds: u64) {
        let mut s = self.pool.0.lock().unwrap();
        if s.routes
            .iter()
            .find(|r| r.id == self.id)
            .is_none_or(|r| r.token == self.token)
        {
            let until =
                Instant::now() + Duration::from_secs(seconds.clamp(1, MAX_RETRY_AFTER_SECONDS));
            let grant = Sha256::digest(&self.token).into();
            s.cooldown
                .entry(self.id.clone())
                .or_default()
                .entry(grant)
                .and_modify(|deadline| *deadline = (*deadline).max(until))
                .or_insert(until);
        }
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        let mut s = self.pool.0.lock().unwrap();
        if let Some(count) = s.active.get_mut(&self.id) {
            *count -= 1;
            if *count == 0 {
                s.active.remove(&self.id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejection_follows_the_token_across_reloads_and_skips_its_sticky_route() {
        let pool = Pool::default();
        let route = |id: &str, token: &str| Route {
            id: id.into(),
            token: token.into(),
            weight: 1,
            expires: None,
        };
        let first = route("one", "old");
        let second = route("two", "other");
        pool.replace(vec![first.clone(), second.clone()]);
        let allowed = ["one".to_string()];
        let lease = pool.reserve(Some("thread"), &allowed, 4).unwrap();
        let concurrent = pool.reserve(Some("thread"), &[], 4).unwrap();
        lease.reject();
        assert!(concurrent.rejected());
        assert!(pool.status()["one"].2);
        assert_eq!(pool.reserve(Some("thread"), &[], 4).unwrap().id, "two");
        pool.replace(vec![second.clone()]);
        pool.replace(vec![first, second]);
        assert_eq!(pool.reserve(None, &allowed, 4).err(), Some(409));
        pool.replace(vec![route("one", "new")]);
        lease.reject();
        assert!(!pool.status()["one"].2);
        assert_eq!(pool.reserve(None, &allowed, 4).unwrap().token, "new");
    }
}
