use bridge::scheduler::*;
fn account(id: &str, w: i32) -> Route {
    Route {
        id: id.into(),
        token: id.into(),
        identity: None,
        refresh_key: None,
        weight: w,
        expires: None,
    }
}
fn pool() -> Pool {
    let p = Pool::default();
    p.replace(vec![account("a", 3), account("b", 1)]);
    p
}
#[test]
fn new_sessions_follow_weights() {
    let p = pool();
    let mut a = 0;
    for i in 0..400 {
        let key = i.to_string();
        let id = p.reserve(Some(&key), &[], 4).unwrap().id.clone();
        a += i32::from(id == "a");
        assert_eq!(p.reserve(Some(&key), &[], 4).unwrap().id, id)
    }
    assert_eq!(a, 300);
    assert_eq!(p.active(), 0);
}
#[test]
fn sticky_until_unavailable() {
    let p = pool();
    let x = p.reserve(Some("s"), &[], 1).unwrap();
    let y = p.reserve(Some("s"), &[], 1).unwrap();
    assert_ne!(x.id, y.id);
    assert_eq!(p.reserve(None, &[], 1).err(), Some(429));
    drop(x);
    drop(y);
    assert_eq!(p.reserve(Some("s"), &[], 1).unwrap().id, "b");
}
#[test]
fn concurrent_first_turn() {
    let p = pool();
    let threads: Vec<_> = (0..4)
        .map(|_| {
            let p = p.clone();
            std::thread::spawn(move || p.reserve(Some("s"), &[], 4).unwrap())
        })
        .collect();
    let leases: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    assert!(leases.iter().all(|l| l.id == "a"));
    assert_eq!(p.active(), 4);
}
#[test]
fn late_failure_cannot_rebind() {
    let p = pool();
    let x = p.reserve(Some("s"), &[], 1).unwrap();
    drop(p.reserve(Some("s"), &[], 1).unwrap());
    x.cool(10);
    assert_eq!(p.reserve(Some("s"), &[], 1).unwrap().id, "b");
    p.replace(vec![account("a", 3)]);
    assert_eq!(p.reserve(None, &[], 4).err(), Some(429));
    p.replace(vec![Route {
        expires: Some(1),
        ..account("b", 2)
    }]);
    assert_eq!(p.reserve(None, &[], 4).err(), Some(503));
}
#[test]
fn cooldown_honors_multi_day_retry_hints_up_to_one_week() {
    let p = pool();
    let lease = p.reserve(None, &[], 4).unwrap();
    for (hint, expected) in [(172800, 172800), (9999999, 604800)] {
        lease.cool(hint);
        assert!((expected - 1..=expected).contains(&p.status()[&lease.id].1));
    }
}
#[test]
fn cooldown_survives_disable_but_not_reauthorization() {
    let p = pool();
    let a = vec!["a".to_owned()];
    p.reserve(None, &a, 4).unwrap().cool(60);
    p.replace(vec![account("b", 1)]);
    p.replace(vec![account("a", 3), account("b", 1)]);
    assert_eq!(p.reserve(None, &a, 4).err(), Some(429));
    p.replace(vec![Route {
        token: "replacement".into(),
        ..account("a", 3)
    }]);
    assert_eq!(p.reserve(None, &a, 4).unwrap().token, "replacement");
}
#[test]
fn late_cooldown_applies_if_the_same_grant_returns() {
    let p = pool();
    let lease = p.reserve(None, &["a".into()], 4).unwrap();
    p.replace(vec![]);
    lease.cool(60);
    p.replace(vec![account("a", 3)]);
    assert_eq!(p.reserve(None, &[], 4).err(), Some(429));
}
#[test]
fn late_failure_cannot_cool_replacement_credentials() {
    let p = pool();
    let old = p.reserve(None, &["a".into()], 4).unwrap();
    p.replace(vec![Route {
        token: "updated".into(),
        ..account("a", 3)
    }]);
    old.cool(60);
    assert_eq!(p.reserve(None, &[], 4).unwrap().token, "updated");
}
#[test]
fn disabled_overlapping_grants_keep_the_replacement_cooldown() {
    for old_first in [true, false] {
        let p = pool();
        let old = p.reserve(None, &["a".into()], 4).unwrap();
        let updated = Route {
            token: "renewed".into(),
            ..account("a", 3)
        };
        p.replace(vec![updated.clone()]);
        let new = p.reserve(None, &[], 4).unwrap();
        p.replace(vec![]);
        if old_first {
            old.cool(300);
        }
        new.cool(60);
        if !old_first {
            old.cool(300);
        }
        drop((old, new));
        p.replace(vec![updated]);
        assert_eq!(p.reserve(None, &[], 4).err(), Some(429));
        assert!((1..=60).contains(&p.status()["a"].1));
    }
}
#[test]
fn model_constraints() {
    let p = pool();
    assert_eq!(p.reserve(None, &["b".into()], 4).unwrap().id, "b");
    assert_eq!(p.reserve(None, &["missing".into()], 4).err(), Some(503));
}

#[test]
fn reimport_preserves_capacity_and_cooldown() {
    let pool = pool();
    let lease = pool.reserve(None, &["a".into()], 1).unwrap();
    pool.replace(vec![]);
    pool.replace(vec![Route {
        id: "new".into(),
        ..account("a", 1)
    }]);
    assert_eq!(pool.status()["new"].0, 1);
    assert_eq!(pool.reserve(None, &[], 1).err(), Some(429));
    lease.cool(60);
    drop(lease);
    assert_eq!(pool.reserve(None, &[], 1).err(), Some(429));
    assert!(pool.status()["new"].1 > 0);
}
