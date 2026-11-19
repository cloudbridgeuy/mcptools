use super::*;
use std::time::Duration;

#[test]
fn startup_and_status_default_to_thirty_seconds() {
    assert_eq!(startup_timeout(), Duration::from_secs(30));
}

#[test]
fn tool_calls_default_to_three_hundred_seconds() {
    assert_eq!(call_timeout(), Duration::from_secs(300));
}
