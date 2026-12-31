use super::super::{Applied, sample_if_live};
use super::*;
use std::rc::Rc;

fn sample(window: &Applied, reading: Preferences) -> bool {
    window.update(false, false, reading, |_| {
        panic!("opaque window changed mode")
    })
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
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

#[test]
fn windows_inversion_intervals_double_without_overflow_or_timeout() {
    for (ms, cycle) in [(1, 2), (530, 1060), (u32::MAX - 1, 8_589_934_588)] {
        let reading = Preferences::windows(ms, None);
        assert_eq!(reading.enabled(), Some(true));
        assert_eq!(reading.cycle, Some(Duration::from_millis(cycle)));
        assert_eq!(reading.timeout, None);
        assert_eq!(reading.reduce_motion, None);
    }
    for (ms, enabled) in [(0, None), (u32::MAX, Some(false))] {
        let reading = Preferences::windows(ms, Some(false));
        assert_eq!(reading.enabled(), enabled);
        assert_eq!(reading.cycle, None);
        assert_eq!(reading.timeout, None);
        assert_eq!(reading.reduce_motion, Some(true));
    }
}

#[test]
fn windows_failed_queries_preserve_independent_signals_across_disable_and_reenable() {
    let window = Applied::default();
    let update = |ms, animation| window.update_preferences(Preferences::windows(ms, animation));
    assert!(!update(0, None));
    assert!(update(500, Some(true)));
    assert!(!update(0, None));
    assert!(update(0, Some(false)));
    let current = window.preferences.get();
    assert_eq!(current.enabled(), Some(true));
    assert_eq!(current.cycle, Some(Duration::from_secs(1)));
    assert_eq!(current.reduce_motion, Some(true));

    assert!(update(u32::MAX, None));
    assert!(!update(0, None));
    assert_eq!(window.preferences.get().enabled(), Some(false));
    assert_eq!(window.preferences.get().reduce_motion, Some(true));
    assert!(update(0, Some(true)));
    assert_eq!(window.preferences.get().enabled(), Some(false));
    assert!(update(300, None));
    let current = window.preferences.get();
    assert_eq!(current.enabled(), Some(true));
    assert_eq!(current.cycle, Some(Duration::from_millis(600)));
    assert_eq!(current.reduce_motion, Some(false));
}

#[test]
fn windows_cycle_changes_redraw_each_live_window_and_stop_after_drop() {
    let first = Rc::new(Applied::default());
    let second = Rc::new(Applied::default());
    let a = Rc::downgrade(&first);
    let b = Rc::downgrade(&second);
    for ms in [500, 300] {
        let read = |window: &Applied| window.update_preferences(Preferences::windows(ms, None));
        for state in [&a, &b] {
            assert!(sample_if_live(state, read));
            assert!(!sample_if_live(state, read));
        }
    }
    drop(first);
    assert!(!sample_if_live(&a, |_| panic!("read after teardown")));
    assert!(sample_if_live(&b, |window| window
        .update_preferences(Preferences::windows(0, Some(false)))));
}

#[test]
fn linux_unknown_then_full_cycle_and_zero_cutoff_preserve_blink_choice() {
    use linux::{LinuxMotion, Reading, Setting::*};

    let mut motion = LinuxMotion::default();
    let window = Applied::default();
    let mut update = |key, value| {
        let mut reading = Reading::default();
        assert!(reading.record("org.gnome.desktop.interface", key, value));
        window.update_preferences(reading.sample(&mut motion))
    };
    assert!(window.preferences.get() == Preferences::default());
    assert!(update("cursor-blink-time", Integer(1200)));
    let timing = window.preferences.get();
    assert_eq!(timing.cycle, Some(Duration::from_millis(1200)));
    assert_eq!(timing.enabled(), None);
    assert_eq!(timing.timeout, None);
    assert_eq!(timing.reduce_motion, None);
    assert!(update("cursor-blink", Boolean(false)));
    assert!(update("cursor-blink-timeout", Integer(0)));
    assert!(!update("cursor-blink", Boolean(true)));
    assert_eq!(window.preferences.get().enabled(), Some(false));
    assert!(update("cursor-blink-timeout", Integer(4)));
    let current = window.preferences.get();
    assert_eq!(current.enabled(), Some(true));
    assert_eq!(current.timeout, Some(Duration::from_secs(4)));
    assert_eq!(current.cycle, timing.cycle);
}

#[test]
fn linux_cycle_bounds_reject_invalid_updates_without_redrawing() {
    use linux::{LinuxMotion, Reading, Setting::Integer};

    let window = Applied::default();
    let mut motion = LinuxMotion::default();
    for (ms, accepted, cached_ms) in [
        (100, true, 100),
        (2501, false, 100),
        (2500, true, 2500),
        (99, false, 2500),
    ] {
        let mut reading = Reading::default();
        let gnome = "org.gnome.desktop.interface";
        let valid = reading.record(gnome, "cursor-blink-time", Integer(ms));
        assert_eq!(valid, accepted);
        let redraw = window.update_preferences(reading.sample(&mut motion));
        assert_eq!(redraw, accepted);
        assert_eq!(
            window.preferences.get().cycle,
            Some(Duration::from_millis(cached_ms))
        );
    }
}

#[test]
fn linux_rejects_wrong_namespace_type_range_and_unit_without_erasing_good_values() {
    use linux::{LinuxMotion, Reading, Setting::*};

    let gnome = "org.gnome.desktop.interface";
    let portal = "org.freedesktop.appearance";
    let mut reading = Reading::default();
    assert!(reading.record(gnome, "cursor-blink", Boolean(false)));
    assert!(reading.record(gnome, "cursor-blink-time", Integer(900)));
    assert!(reading.record(gnome, "cursor-blink-timeout", Integer(6)));
    assert!(reading.record(portal, "reduced-motion", Unsigned(1)));
    for (namespace, key, value) in [
        (portal, "cursor-blink", Boolean(true)),
        (gnome, "cursor-blink", Integer(1)),
        (gnome, "cursor-blink-time", Integer(0)),
        (gnome, "cursor-blink-time", Integer(-1)),
        (gnome, "cursor-blink-timeout", Integer(-1)),
        (gnome, "cursor-blink-timeout", Boolean(false)),
        (gnome, "enable-animations", Unsigned(1)),
        (gnome, "reduced-motion", Unsigned(0)),
        (portal, "reduced-motion", Unsigned(2)),
        (portal, "reduced-motion", Boolean(false)),
        (portal, "color-scheme", Unsigned(0)),
    ] {
        assert!(!reading.record(namespace, key, value));
    }
    let mut motion = LinuxMotion::default();
    let window = Applied::default();
    assert!(window.update_preferences(reading.sample(&mut motion)));
    assert!(!window.update_preferences(Reading::default().sample(&mut motion)));
    let current = window.preferences.get();
    assert_eq!(current.enabled(), Some(false));
    assert_eq!(current.cycle, Some(Duration::from_millis(900)));
    assert_eq!(current.timeout, Some(Duration::from_secs(6)));
    assert_eq!(current.reduce_motion, Some(true));
}

#[test]
fn linux_motion_sources_survive_partial_changes_and_only_redraw_live_windows() {
    use linux::{LinuxMotion, Reading, Setting::*};

    let first = Rc::new(Applied::default());
    let second = Rc::new(Applied::default());
    let mut windows = [
        (Rc::downgrade(&first), LinuxMotion::default()),
        (Rc::downgrade(&second), LinuxMotion::default()),
    ];
    let gnome = "org.gnome.desktop.interface";
    let portal = "org.freedesktop.appearance";
    for (namespace, key, value, reduced, redraw) in [
        (gnome, "enable-animations", Boolean(false), true, true),
        (portal, "reduced-motion", Unsigned(0), true, false),
        (portal, "reduced-motion", Unsigned(1), true, false),
        (gnome, "enable-animations", Boolean(true), true, false),
        (portal, "reduced-motion", Unsigned(0), false, true),
        (portal, "reduced-motion", Unsigned(0), false, false),
    ] {
        let mut change = Reading::default();
        assert!(change.record(namespace, key, value));
        for (state, motion) in &mut windows {
            let changed = sample_if_live(state, |window| {
                let changed = window.update_preferences(change.sample(motion));
                assert_eq!(window.preferences.get().reduce_motion, Some(reduced));
                changed
            });
            assert_eq!(changed, redraw);
        }
    }
    drop(first);
    assert!(!sample_if_live(&windows[0].0, |_| panic!("late signal")));
    let mut change = Reading::default();
    assert!(change.record(portal, "reduced-motion", Unsigned(1)));
    let (state, motion) = &mut windows[1];
    assert!(sample_if_live(state, |window| window
        .update_preferences(change.sample(motion))));
}
