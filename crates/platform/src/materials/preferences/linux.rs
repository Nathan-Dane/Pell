use super::Preferences;
use std::time::Duration;

const APPEARANCE: &str = "org.freedesktop.appearance";
const INTERFACE: &str = "org.gnome.desktop.interface";

#[derive(Clone, Copy, Default)]
pub(in crate::materials) struct LinuxMotion {
    portal: Option<bool>,
    animations: Option<bool>,
}

#[derive(Default)]
pub(super) struct Reading {
    caret: Preferences,
    motion: LinuxMotion,
}

pub(super) enum Setting {
    Boolean(bool),
    Integer(i32),
    Unsigned(u32),
}

impl Reading {
    pub(super) fn record(&mut self, namespace: &str, key: &str, value: Setting) -> bool {
        use Setting::*;

        match (namespace, key, value) {
            (INTERFACE, "cursor-blink", Boolean(enabled)) => self.caret.blink = Some(enabled),
            (INTERFACE, "cursor-blink-time", Integer(ms @ 100..=2500)) => {
                self.caret.cycle = Some(Duration::from_millis(ms as u64));
            }
            (INTERFACE, "cursor-blink-timeout", Integer(seconds)) if seconds >= 0 => {
                self.caret.timeout = Some(Duration::from_secs(seconds as u64));
            }
            (INTERFACE, "enable-animations", Boolean(enabled)) => {
                self.motion.animations = Some(enabled);
            }
            (APPEARANCE, "reduced-motion", Unsigned(value @ 0..=1)) => {
                self.motion.portal = Some(value == 1);
            }
            _ => return false,
        }
        true
    }

    // Neither source can clear a reduction requested by the other.
    pub(super) fn sample(&self, last: &mut LinuxMotion) -> Preferences {
        last.portal = self.motion.portal.or(last.portal);
        last.animations = self.motion.animations.or(last.animations);
        let reduce_motion = match (last.portal, last.animations) {
            (None, None) => None,
            (Some(true), _) | (_, Some(false)) => Some(true),
            _ => Some(false),
        };
        Preferences {
            reduce_motion,
            ..self.caret
        }
    }
}

#[cfg(target_os = "linux")]
mod portal {
    use super::*;
    use crate::materials::{Applied, WindowMaterials, sample_if_live};
    use futures_lite::{Stream, StreamExt, future, stream};
    use gpui::{App, Context, Window};
    use std::{collections::HashMap, rc::Rc};
    use zbus::{Connection, Proxy, zvariant::OwnedValue};

    const SETUP: Duration = Duration::from_secs(5);
    const MIN_INTERVAL: Duration = Duration::from_secs(5);
    const RESYNC: Duration = Duration::from_secs(60);

    impl WindowMaterials {
        /// Start with Design defaults. Activation replaces the previous task,
        /// including any outstanding read, without clearing the cached values.
        pub fn new<T: 'static>(_translucent: bool, window: &mut Window, cx: &Context<T>) -> Self {
            let current = Rc::new(Applied::default());
            monitor(&current, window, cx);
            let state = Rc::downgrade(&current);
            let activation = cx.observe_window_activation(window, move |_, window, cx| {
                if window.is_window_active()
                    && let Some(current) = state.upgrade()
                {
                    monitor(&current, window, cx);
                }
            });
            Self {
                current,
                _activation: activation,
            }
        }
    }

    fn monitor(current: &Rc<Applied>, window: &Window, cx: &App) {
        let state = Rc::downgrade(current);
        let task = window.spawn(cx, async move |cx| {
            let executor = cx.background_executor().clone();
            loop {
                let retry = executor.timer(MIN_INTERVAL);
                let setup = executor.spawn(subscribe());
                if let Some(mut updates) = bounded(executor.timer(SETUP), setup).await {
                    // Reconcile even if a portal restart leaves a silent subscription.
                    let mut resync = executor.timer(RESYNC);
                    loop {
                        let next = executor.spawn(async move {
                            let reading = updates.next().await?;
                            Some((updates, reading))
                        });
                        let Some((stream, reading)) = bounded(&mut resync, next).await else {
                            break;
                        };
                        updates = stream;
                        let apply = |window: &mut Window, _: &mut App| {
                            if sample_if_live(&state, |current| current.apply_linux(&reading)) {
                                window.refresh();
                            }
                        };
                        while cx.update(apply).is_err() {
                            executor.timer(Duration::from_millis(100)).await;
                        }
                    }
                }
                retry.await;
            }
        });
        current.monitor.set(Some(task));
    }

    impl Applied {
        fn apply_linux(&self, reading: &Reading) -> bool {
            let mut motion = self.motion.get();
            let changed = self.update_preferences(reading.sample(&mut motion));
            self.motion.set(motion);
            changed
        }
    }

    async fn bounded<T>(
        deadline: impl Future<Output = ()>,
        work: impl Future<Output = Option<T>>,
    ) -> Option<T> {
        future::or(
            async {
                deadline.await;
                None
            },
            work,
        )
        .await
    }

    type Settings = HashMap<String, HashMap<String, OwnedValue>>;

    async fn subscribe() -> Option<impl Stream<Item = Reading> + Unpin> {
        let bus = Connection::session().await.ok()?;
        let proxy = Proxy::new(
            &bus,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
        )
        .await
        .ok()?;
        let signals = proxy.receive_signal("SettingChanged").await.ok();
        // A D-Bus array of strings, not a structure of two strings.
        let namespaces = vec![APPEARANCE, INTERFACE];
        let reply = proxy.call_method("ReadAll", &namespaces).await.ok()?;
        let snapshot = reply.recv_position();
        let settings: Settings = reply.body().deserialize().ok()?;
        let mut initial = Reading::default();
        for (namespace, entries) in settings {
            for (key, value) in entries {
                record(&mut initial, &namespace, &key, value);
            }
        }

        // Subscribe first to close the startup gap. Queued notifications
        // preceding the snapshot must never roll it back.
        let changes = stream::iter(signals).flatten().filter_map(move |message| {
            if message.recv_position() <= snapshot {
                return None;
            }
            let (namespace, key, value): (String, String, OwnedValue) =
                message.body().deserialize().ok()?;
            let mut change = Reading::default();
            record(&mut change, &namespace, &key, value).then_some(change)
        });
        Some(stream::once(initial).chain(changes))
    }

    fn record(reading: &mut Reading, namespace: &str, key: &str, value: OwnedValue) -> bool {
        let setting = if let Ok(enabled) = bool::try_from(&value) {
            Setting::Boolean(enabled)
        } else if let Ok(number) = i32::try_from(&value) {
            Setting::Integer(number)
        } else if let Ok(number) = u32::try_from(&value) {
            Setting::Unsigned(number)
        } else {
            return false;
        };
        reading.record(namespace, key, setting)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{
            future::{pending, ready},
            pin::pin,
            task::{Context, Poll, Waker},
        };

        #[test]
        fn deadline_wins_over_a_late_result_and_errors_end_the_attempt() {
            let mut cx = Context::from_waker(Waker::noop());
            let expired = bounded(ready(()), ready(Some(1)));
            assert_eq!(pin!(expired).poll(&mut cx), Poll::Ready(None));
            let failed = bounded(pending(), ready(None::<u8>));
            assert_eq!(pin!(failed).poll(&mut cx), Poll::Ready(None));
            let success = bounded(pending(), ready(Some(2)));
            assert_eq!(pin!(success).poll(&mut cx), Poll::Ready(Some(2)));
        }

        #[test]
        fn portal_variants_are_typed_and_independent() {
            let mut reading = Reading::default();
            let mut add = |group, key, value| record(&mut reading, group, key, value);
            assert!(add(INTERFACE, "cursor-blink", true.into()));
            assert!(add(INTERFACE, "cursor-blink-time", 850_i32.into()));
            assert!(add(INTERFACE, "cursor-blink-timeout", 0_i32.into()));
            assert!(add(APPEARANCE, "reduced-motion", 1_u32.into()));
            assert!(!add(APPEARANCE, "reduced-motion", 0_i32.into()));
            assert!(!add(INTERFACE, "cursor-blink-time", 1.0_f64.into()));
            let window = Applied::default();
            assert!(window.apply_linux(&reading));
            assert!(!window.apply_linux(&reading));
            let current = window.preferences.get();
            assert_eq!(current.blink, Some(true));
            assert_eq!(current.enabled(), Some(false));
            assert_eq!(current.cycle, Some(Duration::from_millis(850)));
            assert_eq!(current.reduce_motion, Some(true));
        }
    }
}
