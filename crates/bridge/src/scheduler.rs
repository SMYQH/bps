use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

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
    cooldown: HashMap<String, Instant>,
    sticky: HashMap<String, (String, Instant)>,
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
        let mut cooldown = std::mem::take(&mut s.cooldown);
        cooldown.retain(|id, _| {
            s.routes.iter().any(|old| {
                old.id == *id && routes.iter().any(|r| r.id == *id && r.token == old.token)
            })
        });
        s.cooldown = cooldown;
        s.routes = routes;
        s.scores.clear();
    }
    pub fn active(&self) -> usize {
        self.0.lock().unwrap().active.values().sum()
    }
    pub fn status(&self) -> HashMap<String, (usize, u64)> {
        let s = self.0.lock().unwrap();
        s.routes
            .iter()
            .map(|r| {
                (
                    r.id.clone(),
                    (
                        s.active.get(&r.id).copied().unwrap_or(0),
                        s.cooldown
                            .get(&r.id)
                            .map_or(0, |d| d.saturating_duration_since(Instant::now()).as_secs()),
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
                if r.expires.is_some_and(|e| e <= unix)
                    || (!allowed.is_empty() && !allowed.contains(&r.id))
                {
                    return false;
                }
                error = 429;
                !s.cooldown.get(&r.id).is_some_and(|d| *d > now)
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
    // A late response can cool only its own grant. Only reservation changes bindings.
    pub fn cool(&self, seconds: u64) {
        let mut s = self.pool.0.lock().unwrap();
        if s.routes
            .iter()
            .any(|r| r.id == self.id && r.token == self.token)
        {
            let until = Instant::now() + Duration::from_secs(seconds.clamp(1, 86400));
            s.cooldown
                .entry(self.id.clone())
                .and_modify(|d| *d = (*d).max(until))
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
