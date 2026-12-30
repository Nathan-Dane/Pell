use super::super::{Applied, sample_if_live};
use super::*;
use std::rc::Rc;

fn sample(window: &Applied, reading: Preferences) -> bool {
    window.update(false, false, reading, |_| {
        panic!("opaque window changed mode")
    })
}

#[cfg(not(target_os = "macos"))]
#[test]
fn unsupported_hosts_leave_all_caret_preferences_unknown() {
    let host = WindowMaterials {};
    assert_eq!(host.caret_blink_enabled(), None);
    assert_eq!(host.caret_blink_cycle(), None);
    assert_eq!(host.caret_blink_timeout(), None);
    assert_eq!(host.native_reduced_motion(), None);
}

#[test]
fn macos_non_blinking_is_independent_of_motion_and_supplies_no_timing() {
    for motion in [false, true] {
        for (steady, enabled) in [
            (None, None),
            (Some(true), Some(false)),
            (Some(false), Some(true)),
        ] {
            let reading = Preferences::macos(motion, steady);
            assert_eq!(reading.enabled(), enabled);
            assert_eq!(reading.reduce_motion, Some(motion));
            assert_eq!(reading.cycle, None);
            assert_eq!(reading.timeout, None);
        }
    }
}

#[test]
fn partial_reads_keep_each_last_good_signal() {
    let window = Applied::default();
    let unknown = Preferences::default();
    assert!(!sample(&window, unknown));
    assert_eq!(window.preferences.get().enabled(), None);
    let initial = Preferences {
        blink: Some(false),
        cycle: Some(Duration::from_millis(900)),
        timeout: Some(Duration::from_secs(3)),
        reduce_motion: Some(true),
    };
    assert!(sample(&window, initial));
    assert!(!sample(&window, unknown));
    assert_eq!(window.preferences.get().enabled(), Some(false));

    let timing = Preferences {
        cycle: Some(Duration::from_millis(1200)),
        timeout: Some(Duration::from_secs(2)),
        ..unknown
    };
    assert!(sample(&window, timing));
    let current = window.preferences.get();
    assert_eq!(current.enabled(), Some(false));
    assert_eq!(current.reduce_motion, Some(true));
    assert!(sample(
        &window,
        Preferences {
            blink: Some(true),
            reduce_motion: Some(false),
            ..unknown
        }
    ));
    let current = window.preferences.get();
    assert_eq!(current.enabled(), Some(true));
    assert_eq!(current.reduce_motion, Some(false));
    assert_eq!(current.cycle, timing.cycle);
    assert_eq!(current.timeout, timing.timeout);
}

#[test]
fn zero_timeout_masks_blink_changes_until_a_positive_cutoff_arrives() {
    let window = Applied::default();
    let steady = Preferences {
        timeout: Some(Duration::ZERO),
        ..Default::default()
    };
    assert!(sample(&window, steady));
    for blink in [false, true] {
        assert!(!sample(
            &window,
            Preferences {
                blink: Some(blink),
                ..steady
            }
        ));
        assert_eq!(window.preferences.get().enabled(), Some(false));
    }
    assert!(sample(
        &window,
        Preferences {
            timeout: Some(Duration::from_secs(1)),
            ..Default::default()
        }
    ));
    assert_eq!(window.preferences.get().enabled(), Some(true));
}

#[test]
fn each_live_window_redraws_once_per_change_and_queued_reads_stop_at_teardown() {
    let first = Rc::new(Applied::default());
    let second = Rc::new(Applied::default());
    let queued = Rc::downgrade(&first);
    let other = Rc::downgrade(&second);
    for blink in [true, false, true] {
        let reading = Preferences {
            blink: Some(blink),
            ..Default::default()
        };
        for state in [&queued, &other] {
            assert!(sample_if_live(state, |window| sample(window, reading)));
            assert!(!sample_if_live(state, |window| sample(window, reading)));
        }
    }
    drop(first);
    assert!(!sample_if_live(&queued, |_| panic!("read after teardown")));
    assert!(sample_if_live(&other, |window| sample(
        window,
        Preferences {
            blink: Some(false),
            ..Default::default()
        }
    )));
}
