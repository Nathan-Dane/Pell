//! One user-initiated request to the session file manager.
use std::{future::poll_fn, path::Path, pin::pin, task::Poll, time::Duration};

use gpui::BackgroundExecutor;
use url::Url;

const FILE_MANAGER: &str = "org.freedesktop.FileManager1";
const OBJECT: &str = "/org/freedesktop/FileManager1";

pub enum RevealTarget<'a> {
    File(&'a Path),
    Folder(&'a Path),
    Link(&'a Path),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RevealOutcome {
    /// The manager acknowledged ShowItems. Selection is up to the manager.
    Accepted,
    Unavailable,
    Refused,
    /// The deadline elapsed before ShowItems could start.
    TimedOut,
    /// The request may have taken effect. Never retry automatically.
    Unconfirmed,
}

/// For a listed item, first run `listed.check_reveal()` on a worker and
/// check `can_deliver_reveal` on return. Pass the original kind and path.
/// For the current document, require a live file binding.
///
/// Run on the window task. `current` must synchronously recheck the grant,
/// target, focus and feedback generation (or the current document and its
/// live path) without disk I/O. None suppresses stale feedback. Consume the
/// result before yielding again.
pub async fn reveal_in_file_manager(
    target: RevealTarget<'_>,
    executor: &BackgroundExecutor,
    current: impl FnMut(&Path) -> bool,
) -> Option<RevealOutcome> {
    reveal(
        target,
        current,
        executor.timer(Duration::from_secs(5)),
        async { zbus::Connection::session().await.ok() },
        show_items,
    )
    .await
}

// A vector encodes the D-Bus array of strings, even for one URI.
type ShowItems = (Vec<String>, &'static str);

async fn show_items(bus: zbus::Connection, body: ShowItems) -> RevealOutcome {
    use RevealOutcome::*;

    match bus
        .call_method(
            Some(FILE_MANAGER),
            OBJECT,
            Some(FILE_MANAGER),
            "ShowItems",
            &body,
        )
        .await
    {
        Ok(_) => Accepted,
        Err(zbus::Error::MethodError(name, ..)) => method_error(name.as_str()),
        Err(_) => Unconfirmed,
    }
}

fn method_error(name: &str) -> RevealOutcome {
    use RevealOutcome::*;

    match name {
        "org.freedesktop.DBus.Error.ServiceUnknown"
        | "org.freedesktop.DBus.Error.NameHasNoOwner"
        | "org.freedesktop.DBus.Error.UnknownObject"
        | "org.freedesktop.DBus.Error.UnknownInterface"
        | "org.freedesktop.DBus.Error.UnknownMethod" => Unavailable,
        "org.freedesktop.DBus.Error.NoReply"
        | "org.freedesktop.DBus.Error.Timeout"
        | "org.freedesktop.DBus.Error.TimedOut"
        | "org.freedesktop.DBus.Error.Disconnected" => Unconfirmed,
        _ => Refused,
    }
}

async fn reveal<C, Reply: Future<Output = RevealOutcome>>(
    target: RevealTarget<'_>,
    mut current: impl FnMut(&Path) -> bool,
    deadline: impl Future<Output = ()>,
    connect: impl Future<Output = Option<C>>,
    send: impl FnOnce(C, ShowItems) -> Reply,
) -> Option<RevealOutcome> {
    use RevealOutcome::*;

    let (path, link) = match target {
        RevealTarget::File(path) | RevealTarget::Folder(path) => (path, false),
        RevealTarget::Link(path) => (path, true),
    };
    if !current(path) {
        return None;
    }
    if link || path.as_os_str().as_encoded_bytes().contains(&0) {
        return Some(Refused);
    }
    let Ok(uri) = Url::from_file_path(path) else {
        return Some(Refused);
    };
    let body = (vec![uri.into()], "");
    let mut deadline = pin!(deadline);
    let mut connect = pin!(connect);
    let connection = poll_fn(|cx| {
        if deadline.as_mut().poll(cx).is_ready() {
            return Poll::Ready(None);
        }
        connect.as_mut().poll(cx).map(Some)
    })
    .await;

    let outcome = match connection {
        None => TimedOut,
        Some(None) => Unavailable,
        Some(Some(bus)) => {
            // Keep the call local so timeout or cancellation drops it. Until
            // its first poll we know the manager hasn't received anything.
            let mut request = pin!(async { send(bus, body).await });
            let mut timeout = TimedOut;
            poll_fn(|cx| {
                if deadline.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(Some(timeout));
                }
                if !current(path) {
                    return Poll::Ready(None);
                }
                timeout = Unconfirmed;
                request.as_mut().poll(cx).map(Some)
            })
            .await?
        }
    };
    current(path).then_some(outcome)
}

#[cfg(test)]
mod tests {
    use super::{RevealOutcome::*, RevealTarget::*, *};
    use std::{
        cell::Cell,
        future::{pending, ready},
        rc::Rc,
        task::{Context, Waker},
    };

    fn poll<F: Future>(future: std::pin::Pin<&mut F>) -> Poll<F::Output> {
        future.poll(&mut Context::from_waker(Waker::noop()))
    }

    #[test]
    fn one_encoded_uri_and_empty_startup_id() {
        let path = Path::new("/tmp/a #?%&+é.txt");
        let result = reveal(
            File(path),
            |candidate| candidate == path,
            pending(),
            ready(Some(())),
            |(), (uris, startup)| async move {
                assert_eq!(uris, ["file:///tmp/a%20%23%3F%25&+%C3%A9.txt"]);
                assert_eq!(startup, "");
                Accepted
            },
        );
        assert_eq!(poll(pin!(result)), Poll::Ready(Some(Accepted)));
    }

    #[test]
    fn refuses_links_and_invalid_paths_before_connecting() {
        for target in [
            Link(Path::new("/tmp/link")),
            File(Path::new("relative")),
            File(Path::new("/tmp/invalid\0name")),
        ] {
            let result = reveal(target, |_| true, pending(), pending(), |(), _| pending());
            assert_eq!(poll(pin!(result)), Poll::Ready(Some(Refused)));
        }
    }

    #[test]
    fn stale_grant_during_connection_prevents_dispatch() {
        let grant = Cell::new(true);
        let result = reveal(
            Folder(Path::new("/tmp/folder")),
            |_| grant.get(),
            pending(),
            async {
                grant.set(false);
                Some(())
            },
            |(), _| async { panic!("stale request") },
        );
        assert_eq!(poll(pin!(result)), Poll::Ready(None));
    }

    #[test]
    fn focus_loss_discards_feedback() {
        let focused = Cell::new(true);
        let result = reveal(
            File(Path::new("/tmp/file")),
            |_| focused.get(),
            pending(),
            ready(Some(())),
            |(), _| async {
                focused.set(false);
                Refused
            },
        );
        assert_eq!(poll(pin!(result)), Poll::Ready(None));
    }

    #[test]
    fn one_deadline_drops_pending_work_without_retry() {
        for connected in [false, true] {
            let expired = Cell::new(false);
            let calls = Cell::new(0);
            let lifetime = Rc::new(());
            let connection = lifetime.clone();
            let deadline = poll_fn(|_| match expired.get() {
                true => Poll::Ready(()),
                false => Poll::Pending,
            });
            let result = reveal(
                File(Path::new("/tmp/file")),
                |_| true,
                deadline,
                async move {
                    if !connected {
                        pending::<()>().await;
                    }
                    Some(connection)
                },
                |connection, _| {
                    calls.set(calls.get() + 1);
                    async move {
                        let _connection = connection;
                        pending().await
                    }
                },
            );
            let mut result = pin!(result);
            assert_eq!(poll(result.as_mut()), Poll::Pending);
            expired.set(true);
            let expected = if connected { Unconfirmed } else { TimedOut };
            assert_eq!(poll(result), Poll::Ready(Some(expected)));
            assert_eq!(calls.get(), usize::from(connected));
            assert_eq!(Rc::strong_count(&lifetime), 1);
        }
    }

    #[test]
    fn missing_service_refusal_and_lost_reply_are_distinct() {
        for (error, expected) in [
            ("org.freedesktop.DBus.Error.ServiceUnknown", Unavailable),
            ("org.freedesktop.DBus.Error.AccessDenied", Refused),
            ("org.freedesktop.DBus.Error.NoReply", Unconfirmed),
        ] {
            let result = reveal(
                File(Path::new("/tmp/file")),
                |_| true,
                pending(),
                ready(Some(())),
                |(), _| ready(method_error(error)),
            );
            assert_eq!(poll(pin!(result)), Poll::Ready(Some(expected)));
        }
    }
}
