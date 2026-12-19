use super::*;
#[test]
fn starts_stopped() {
    assert!(!Service::default().running());
}
#[test]
fn close_hides_window() {
    assert!(hide_on_close("main"));
    assert!(!hide_on_close("login"));
}
