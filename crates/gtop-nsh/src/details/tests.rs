use super::*;

/// Before the refresh loop has made the machine's state, a request on the
/// system source answers "not ready" and signals nothing.
#[test]
fn the_system_control_waits_for_the_shared_state_and_kills_nothing_without_it() {
    let core = OnceLock::new();
    let key = ProcessKey::from(&gtop_model::test_data::process(2, "idle", 0.0));
    assert_eq!(
        ProcessControl::System.kill(&core, key),
        Err(NOT_READY.to_owned())
    );
    assert_eq!(
        ProcessControl::System.environment(&core, key),
        Err(NOT_READY.to_owned())
    );
}
