use bridge::scheduler::*;
fn account(id: &str, w: i32) -> Route {
    Route {
        id: id.into(),
        token: id.into(),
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
fn model_constraints() {
    let p = pool();
    assert_eq!(p.reserve(None, &["b".into()], 4).unwrap().id, "b");
    assert_eq!(p.reserve(None, &["missing".into()], 4).err(), Some(503));
}
